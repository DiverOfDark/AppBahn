//! Environments, compiled programs and their bindings.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, LazyLock};

use cel_core::{
    Budget, CelType, CheckError, CheckErrorKind, CompileError as CoreCompileError, Expr,
    FunctionDecl, MapActivation, OverloadDecl, SpannedExpr, Value as V,
};

use crate::bridge::{self, Objects, Registry};
use crate::error::{CompileError, EnvError, EvalError, Issue};
use crate::library;
use crate::types::Type;
use crate::value::Value;

/// The most steps an evaluation takes unless its caller sets another budget:
/// the per-expression cost limit of Kubernetes validation rules. A step is
/// the evaluation of one node of the expression, so a macro over a list
/// costs its body's steps once per element; each byte, element or entry an
/// operator or function returns, as building it is work too; and each value
/// of the result, which is converted for the caller.
pub const DEFAULT_WORK_BUDGET: u64 = 1_000_000;

/// The longest expression that compiles, in characters, as in cel-go.
pub const MAX_EXPRESSION_LENGTH: usize = 100_000;

/// The deepest an expression may nest, after its macros expand: `(((x)))`,
/// `-(-(-x))`, `a + b + c` and `a.b.c` each nest one level per operator.
pub const MAX_NESTING: usize = cel_core::parser::MAX_NESTING;

/// The variables expressions may use, with their types, and the functions
/// they may call: CEL's standard library, the strings and optionals
/// extensions, `cel.bind`, and the Kubernetes libraries (`quantity`, `url`,
/// `ip`, `cidr`, `format`, `semver`, the lists library, `regex`'s `find` and
/// `findAll`, and the sets extension).
///
/// An environment is built once and compiles any number of expressions.
pub struct Env {
    core: cel_core::Env,
    variables: BTreeMap<String, Type>,
    objects: Arc<Objects>,
}

impl Env {
    /// An environment with these variables. Fails when a name is not a CEL
    /// identifier, or identifiers joined by dots, or is given twice, or when two different object types in
    /// the variables' types have one name.
    pub fn new<N: Into<String>>(
        variables: impl IntoIterator<Item = (N, Type)>,
    ) -> Result<Env, EnvError> {
        let mut vars = BTreeMap::new();
        let mut objects = Objects::new();
        for (name, ty) in variables {
            let name = name.into();
            if !is_identifier(&name) {
                return Err(EnvError::new(format!(
                    "the variable name {name:?} is not an identifier"
                )));
            }
            let mut found = Objects::new();
            ty.objects(&mut found);
            for (type_name, o) in found {
                match objects.get(&type_name) {
                    Some(seen) if seen != &o => {
                        return Err(EnvError::new(format!(
                            "two different object types are named {type_name}"
                        )));
                    }
                    Some(_) => {}
                    None => {
                        objects.insert(type_name, o);
                    }
                }
            }
            if vars.insert(name.clone(), ty).is_some() {
                return Err(EnvError::new(format!("the variable {name} is given twice")));
            }
        }
        let objects = Arc::new(objects);
        let mut core = cel_core::Env::with_standard_library()
            .with_extension(cel_core::ext::string_extension())
            .with_extension(cel_core::ext::optionals_extension())
            .with_proto_registry(Arc::new(Registry::new(objects.clone())));
        core.add_type_constant(
            "optional_type",
            cel_core::CelType::optional(cel_core::CelType::Dyn),
        );
        for decl in library::functions() {
            core.add_function(decl);
        }
        for (name, ty) in &vars {
            core.add_variable(name, ty.to_core());
        }
        Ok(Env {
            core,
            variables: vars,
            objects,
        })
    }

    /// This environment with a lookup function `name(string)`, which gives
    /// a map of strings to strings. Its values come with each evaluation's
    /// bindings ([`Bindings::insert_lookup`]), so the same bindings still
    /// give the same value; a key they hold no value for fails the
    /// evaluation with [`EvalError::Lookup`], naming it. Fails when `name`
    /// is not an identifier, or is a variable's or a function's name.
    pub fn with_lookup(mut self, name: &str) -> Result<Env, EnvError> {
        if !is_identifier(name) || name.contains('.') {
            return Err(EnvError::new(format!(
                "the function name {name:?} is not an identifier"
            )));
        }
        if self.variables.contains_key(name) || self.core.functions().contains_key(name) {
            return Err(EnvError::new(format!("the name {name} is taken")));
        }
        let function = name.to_owned();
        let overload = OverloadDecl::function(
            format!("{name}_string"),
            vec![CelType::String],
            CelType::map(CelType::String, CelType::String),
        )
        .with_impl(move |args| {
            let Some(V::String(key)) = args.first() else {
                return V::error(cel_core::EvalError::no_matching_overload(&function));
            };
            LOOKUPS.with(|lookups| {
                let mut lookups = lookups.borrow_mut();
                let found = lookups
                    .as_ref()
                    .and_then(|l| l.values.get(&(function.clone(), key.to_string())))
                    .cloned();
                found.unwrap_or_else(|| {
                    if let Some(l) = lookups.as_mut() {
                        l.missing
                            .get_or_insert_with(|| (function.clone(), key.to_string()));
                    }
                    V::error(cel_core::EvalError::invalid_argument(format!(
                        "{function}({key:?}) has no value given"
                    )))
                })
            })
        });
        self.core
            .add_function(FunctionDecl::new(name).with_overload(overload));
        Ok(self)
    }

    /// Parses and type-checks an expression. The error names each fault
    /// with its position: an undeclared variable or field, an unknown
    /// function, arguments no overload of a function takes, a syntax error.
    pub fn compile(&self, expr: &str) -> Result<Program, CompileError> {
        self.check_length(expr)?;
        let ast = self.core.compile(expr).map_err(|e| issues(expr, &e))?;
        let result_type = ast
            .result_type()
            .map_or(Type::Dyn, |t| Type::from_core(t, &self.objects));
        self.program(expr, &ast, result_type)
    }

    /// Parses an expression without type-checking it: its type is `dyn`,
    /// and a fault the checker would find shows only when it runs. For
    /// expressions whose variables have no useful types; templates always
    /// type-check theirs.
    pub fn compile_unchecked(&self, expr: &str) -> Result<Program, CompileError> {
        self.check_length(expr)?;
        let ast = self.core.parse_only(expr).map_err(|e| issues(expr, &e))?;
        self.program(expr, &ast, Type::Dyn)
    }

    fn check_length(&self, expr: &str) -> Result<(), CompileError> {
        let length = expr.chars().count();
        if length > MAX_EXPRESSION_LENGTH {
            return Err(CompileError::new(
                expr,
                vec![Issue::new(
                    format!(
                        "the expression is {length} characters long, more than the {MAX_EXPRESSION_LENGTH} allowed"
                    ),
                    0..0,
                )],
            ));
        }
        Ok(())
    }

    fn program(
        &self,
        expr: &str,
        ast: &cel_core::Ast,
        result_type: Type,
    ) -> Result<Program, CompileError> {
        let program = self.core.program(ast).map_err(|e| issues(expr, &e))?;
        Ok(Program {
            program,
            result_type,
        })
    }
}

impl fmt::Debug for Env {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Env")
            .field("variables", &self.variables)
            .finish_non_exhaustive()
    }
}

/// A compiled expression, ready to evaluate any number of times, from any
/// thread.
pub struct Program {
    program: cel_core::Program,
    result_type: Type,
}

impl fmt::Debug for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Program")
            .field("result_type", &self.result_type)
            .finish_non_exhaustive()
    }
}

impl Program {
    /// The type the checker gave the expression; `dyn` when it was compiled
    /// unchecked, or when its type depends on `dyn` values.
    pub fn result_type(&self) -> &Type {
        &self.result_type
    }

    /// Evaluates the expression with these values for the environment's
    /// variables, within [`DEFAULT_WORK_BUDGET`] steps.
    pub fn eval(&self, bindings: &Bindings) -> Result<Value, EvalError> {
        self.eval_with_budget(bindings, DEFAULT_WORK_BUDGET)
    }

    /// Evaluates the expression within `budget` steps; see
    /// [`DEFAULT_WORK_BUDGET`].
    pub fn eval_with_budget(&self, bindings: &Bindings, budget: u64) -> Result<Value, EvalError> {
        let mut activation = MapActivation::new();
        for (name, v) in &bindings.values {
            activation.insert(name.clone(), bridge::to_core(v)?);
        }
        let mut lookups = Lookups::default();
        for (key, v) in &bindings.lookups {
            lookups.values.insert(key.clone(), bridge::to_core(v)?);
        }
        let steps = Budget::new(budget);
        let outer = LOOKUPS.with(|l| l.replace(Some(lookups)));
        let result = self.program.eval_with_budget(&activation, &steps);
        let lookups = LOOKUPS.with(|l| l.replace(outer));
        if let Some((function, key)) = lookups.and_then(|l| l.missing) {
            return Err(EvalError::Lookup { function, key });
        }
        let mut left = steps.remaining();
        match bridge::from_core(&result, &mut left) {
            _ if steps.exhausted() => Err(EvalError::WorkLimit { budget }),
            Some(value) => value,
            None => Err(EvalError::WorkLimit { budget }),
        }
    }
}

/// The values a lookup function gives during one evaluation, and the
/// first key it was asked for and had no value for.
#[derive(Default)]
struct Lookups {
    values: BTreeMap<(String, String), V>,
    missing: Option<(String, String)>,
}

thread_local! {
    /// The lookups of the evaluation running on this thread.
    static LOOKUPS: RefCell<Option<Lookups>> = const { RefCell::new(None) };
}

/// The values of an environment's variables for one evaluation, and of its
/// lookup functions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bindings {
    values: BTreeMap<String, Value>,
    /// By function and key.
    lookups: BTreeMap<(String, String), Value>,
    /// The variables whose values are secret.
    secret: BTreeSet<String>,
}

impl Bindings {
    /// No values.
    pub fn new() -> Bindings {
        Bindings::default()
    }

    /// These bindings and `name` bound to `value`.
    pub fn with(mut self, name: impl Into<String>, value: Value) -> Bindings {
        self.insert(name, value);
        self
    }

    /// Binds `name` to `value`, in place of any value it had.
    pub fn insert(&mut self, name: impl Into<String>, value: Value) {
        self.values.insert(name.into(), value);
    }

    /// Gives the value the lookup function `function` returns for `key`;
    /// see [`Env::with_lookup`]. The value is a map of strings to strings.
    pub fn insert_lookup(
        &mut self,
        function: impl Into<String>,
        key: impl Into<String>,
        value: Value,
    ) {
        self.lookups.insert((function.into(), key.into()), value);
    }

    /// Marks the value of `name` as secret, so whoever reports an
    /// evaluation that reads it knows to keep its error messages, which may
    /// quote the values it read, to itself.
    pub fn mark_secret(&mut self, name: impl Into<String>) {
        self.secret.insert(name.into());
    }

    /// Whether the value of `name` is marked secret.
    pub fn is_secret(&self, name: &str) -> bool {
        self.secret.contains(name)
    }
}

impl<N: Into<String>> FromIterator<(N, Value)> for Bindings {
    fn from_iter<I: IntoIterator<Item = (N, Value)>>(iter: I) -> Bindings {
        Bindings {
            values: iter.into_iter().map(|(n, v)| (n.into(), v)).collect(),
            lookups: BTreeMap::new(),
            secret: BTreeSet::new(),
        }
    }
}

/// The variables an expression reads: every name it uses outside the
/// scope of a macro's or `cel.bind`'s own variable, so in
/// `xs.map(db, db.name)` the `db` inside is the item, not a variable `db`.
/// Function names are not variables. `None` when the expression does not
/// parse.
pub fn free_variables(expr: &str) -> Option<BTreeSet<String>> {
    static PARSER: LazyLock<Option<Env>> =
        LazyLock::new(|| Env::new(Vec::<(String, Type)>::new()).ok());
    let ast = PARSER.as_ref()?.core.parse_only(expr).ok()?;
    let mut out = BTreeSet::new();
    let mut bound = Vec::new();
    collect_free(ast.expr(), &mut bound, &mut out);
    Some(out)
}

fn collect_free(expr: &SpannedExpr, bound: &mut Vec<String>, out: &mut BTreeSet<String>) {
    let mut walk = |e: &SpannedExpr, bound: &mut Vec<String>| collect_free(e, bound, out);
    match &expr.node {
        Expr::Ident(name) | Expr::RootIdent(name) => {
            if !bound.contains(name) {
                out.insert(name.clone());
            }
        }
        Expr::List(items) => items.iter().for_each(|i| walk(&i.expr, bound)),
        Expr::Map(entries) => entries.iter().for_each(|e| {
            walk(&e.key, bound);
            walk(&e.value, bound);
        }),
        Expr::Struct { fields, .. } => fields.iter().for_each(|f| walk(&f.value, bound)),
        Expr::Unary { expr, .. }
        | Expr::Member { expr, .. }
        | Expr::MemberTestOnly { expr, .. } => walk(expr, bound),
        Expr::Binary { left, right, .. } => {
            walk(left, bound);
            walk(right, bound);
        }
        Expr::Ternary {
            cond,
            then_expr,
            else_expr,
        } => {
            walk(cond, bound);
            walk(then_expr, bound);
            walk(else_expr, bound);
        }
        Expr::Index { expr, index, .. } => {
            walk(expr, bound);
            walk(index, bound);
        }
        Expr::Call { expr, args } => {
            // A global function's name is no variable; a method's receiver
            // is read.
            if !matches!(expr.node, Expr::Ident(_) | Expr::RootIdent(_)) {
                walk(expr, bound);
            }
            args.iter().for_each(|a| walk(a, bound));
        }
        Expr::Comprehension(c) => {
            walk(&c.iter_range, bound);
            walk(&c.accu_init, bound);
            let outer = bound.len();
            bound.push(c.accu_var.clone());
            walk(&c.result, bound);
            bound.push(c.iter_var.clone());
            if !c.iter_var2.is_empty() {
                bound.push(c.iter_var2.clone());
            }
            walk(&c.loop_condition, bound);
            walk(&c.loop_step, bound);
            bound.truncate(outer);
        }
        Expr::Bind {
            var_name,
            init,
            body,
        } => {
            walk(init, bound);
            bound.push(var_name.clone());
            walk(body, bound);
            bound.pop();
        }
        Expr::Null
        | Expr::Bool(_)
        | Expr::Int(_)
        | Expr::UInt(_)
        | Expr::Float(_)
        | Expr::String(_)
        | Expr::Bytes(_)
        | Expr::Error => {}
    }
}

/// The engine's errors as issues with positions.
fn issues(expr: &str, error: &CoreCompileError) -> CompileError {
    let issues = match error {
        CoreCompileError::Parse(errors) => errors
            .iter()
            .map(|e| Issue::new(e.message.clone(), e.span.clone()))
            .collect(),
        CoreCompileError::Check(errors) => errors
            .iter()
            .map(|e| Issue::new(e.to_string(), check_span(expr, e)))
            .collect(),
        CoreCompileError::NoAst => vec![Issue::new(error.to_string(), 0..0)],
    };
    CompileError::new(expr, issues)
}

/// Where a checker error points, as cel-go points: an undefined field at the
/// dot before it, not at the start of the expression it is selected from.
fn check_span(expr: &str, error: &CheckError) -> Range<usize> {
    let span = error.span.clone();
    if let CheckErrorKind::UndefinedField { .. } = error.kind
        && let Some(dot) = expr.get(span.clone()).and_then(|text| text.rfind('.'))
    {
        return span.start + dot..span.start + dot + 1;
    }
    span
}

/// Whether a variable name is an identifier, or identifiers joined by dots
/// (`a.b.c`), which an expression reads as one name.
fn is_identifier(name: &str) -> bool {
    name.split('.').all(|part| {
        let mut chars = part.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared<T: Send + Sync>() {}

    #[test]
    fn free_variables_leave_out_macro_variables_and_function_names() {
        let free = |e: &str| {
            free_variables(e)
                .expect("parses")
                .into_iter()
                .collect::<Vec<_>>()
        };
        assert_eq!(free("params.names.map(config, config)"), ["params"]);
        assert_eq!(free("xs.map(x, x + y)"), ["xs", "y"]);
        assert_eq!(free("xs.all(i, v, v > i)"), ["xs"]);
        assert_eq!(free("size(db.spec) > 0 && has(app.status)"), ["app", "db"]);
        assert_eq!(free("'db' + \"app\""), Vec::<String>::new());
        assert_eq!(free("xs.map(db, db).size() + db.n"), ["db", "xs"]);
        assert!(free_variables("a +").is_none());
    }

    #[test]
    fn environments_and_programs_are_shared_between_threads() {
        shared::<Env>();
        shared::<Program>();
    }

    #[test]
    fn variable_names_are_identifiers() {
        assert!(Env::new([("a.b_2", Type::Int)]).is_ok());
        for bad in ["", "2a", "a-b", "a..b", ".a"] {
            assert!(Env::new([(bad, Type::Int)]).is_err(), "{bad:?}");
        }
        let twice = Env::new([("a", Type::Int), ("a", Type::String)]).unwrap_err();
        assert_eq!(twice.to_string(), "the variable a is given twice");
    }

    #[test]
    fn a_lookup_gives_the_bound_value_and_names_a_key_without_one() {
        let env = Env::new([("name", Type::String)])
            .and_then(|e| e.with_lookup("secret"))
            .unwrap();
        let program = env.compile("secret(name + '-app').password").unwrap();
        assert_eq!(program.result_type(), &Type::String);
        let mut bindings = Bindings::new().with("name", Value::String("shop".into()));
        assert_eq!(
            program.eval(&bindings),
            Err(EvalError::Lookup {
                function: "secret".into(),
                key: "shop-app".into()
            })
        );
        let map = Type::Map(Box::new(Type::String), Box::new(Type::String));
        let value = Value::from_json(&map, &serde_json::json!({"password": "p4ss"})).unwrap();
        bindings.insert_lookup("secret", "shop-app", value);
        assert_eq!(program.eval(&bindings), Ok(Value::String("p4ss".into())));
        let taken = Env::new([("secret", Type::Int)]).and_then(|e| e.with_lookup("secret"));
        assert!(taken.is_err());
        assert!(env.with_lookup("size").is_err(), "a standard function");
    }

    #[test]
    fn long_expressions_do_not_compile() {
        let env = Env::new([("x", Type::Int)]).unwrap();
        let long = format!("x{}", " ".repeat(MAX_EXPRESSION_LENGTH));
        let error = env.compile(&long).unwrap_err();
        assert!(
            error.to_string().contains("more than the 100000 allowed"),
            "{error}"
        );
        assert!(env.compile(&long[..MAX_EXPRESSION_LENGTH]).is_ok());
    }
}
