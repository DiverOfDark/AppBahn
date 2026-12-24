//! The errors of building an environment, compiling an expression,
//! evaluating it, and converting values.

use std::fmt;
use std::ops::Range;

/// Why an expression did not compile: it does not parse, or does not
/// type-check, or breaks a limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompileError {
    expr: String,
    issues: Vec<Issue>,
}

/// One fault in an expression, at a position in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    message: String,
    span: Range<usize>,
}

impl CompileError {
    pub(crate) fn new(expr: &str, issues: Vec<Issue>) -> CompileError {
        CompileError {
            expr: expr.to_owned(),
            issues,
        }
    }

    /// The faults, in the order found.
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }
}

impl Issue {
    pub(crate) fn new(message: impl Into<String>, span: Range<usize>) -> Issue {
        Issue {
            message: message.into(),
            span,
        }
    }

    /// What is wrong, such as `undeclared reference to 'x'`.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Where the fault is, in bytes of the expression.
    pub fn span(&self) -> Range<usize> {
        self.span.clone()
    }
}

impl fmt::Display for CompileError {
    /// Each fault as cel-go prints it: its position, the line of the
    /// expression, and a caret under the fault.
    ///
    /// ```text
    /// ERROR: <input>:1:8: undeclared reference to 'x'
    ///  | 1 + 2 + x
    ///  | .......^
    /// ```
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let expr = &self.expr;
        for (i, issue) in self.issues.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            let mut at = issue.span.start.min(expr.len());
            while !expr.is_char_boundary(at) {
                at -= 1;
            }
            let start = expr[..at].rfind('\n').map_or(0, |i| i + 1);
            let end = expr[at..].find('\n').map_or(expr.len(), |i| at + i);
            let line = expr[..at].matches('\n').count() + 1;
            let column = expr[start..at].chars().count();
            write!(
                f,
                "ERROR: <input>:{line}:{}: {}\n | {}\n | {}^",
                column + 1,
                issue.message,
                &expr[start..end],
                ".".repeat(column),
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for CompileError {}

/// Why an expression did not evaluate to a value.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EvalError {
    /// The expression failed: a key that is not there, an overflow, a
    /// division by zero, a library function given a value it does not take.
    Failed(String),
    /// The expression did more work than its budget allows: more than
    /// `budget` steps, counted as [`DEFAULT_WORK_BUDGET`] describes.
    ///
    /// [`DEFAULT_WORK_BUDGET`]: crate::DEFAULT_WORK_BUDGET
    WorkLimit {
        /// The budget, in steps.
        budget: u64,
    },
    /// The expression called a lookup function, such as `secret('x')`, with
    /// a key the bindings hold no value for: the caller may find the value,
    /// bind it with [`Bindings::insert_lookup`] and evaluate again.
    ///
    /// [`Bindings::insert_lookup`]: crate::Bindings::insert_lookup
    Lookup {
        /// The function's name.
        function: String,
        /// The key it was called with.
        key: String,
    },
    /// A function the caller gave the environment failed, with its own
    /// message ([`Env::with_function`], [`Env::with_bound_function`]).
    ///
    /// [`Env::with_function`]: crate::Env::with_function
    /// [`Env::with_bound_function`]: crate::Env::with_bound_function
    Function {
        /// The function's name.
        function: String,
        /// Why it failed.
        message: String,
    },
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EvalError::Failed(message) => f.write_str(message),
            EvalError::WorkLimit { budget } => write!(
                f,
                "the expression exceeded its work limit of {budget} steps"
            ),
            EvalError::Lookup { function, key } => {
                write!(f, "{function}({key:?}) has no value given")
            }
            EvalError::Function { function, message } => write!(f, "{function}(): {message}"),
        }
    }
}

impl std::error::Error for EvalError {}

/// A value that does not convert: JSON that does not match a type, or a
/// value JSON cannot hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueError(String);

impl ValueError {
    pub(crate) fn new(message: impl Into<String>) -> ValueError {
        ValueError(message.into())
    }
}

impl fmt::Display for ValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ValueError {}

/// An environment that cannot be built: a variable name that is not an
/// identifier, a name given twice, or two object types with one name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvError(String);

impl EnvError {
    pub(crate) fn new(message: impl Into<String>) -> EnvError {
        EnvError(message.into())
    }
}

impl fmt::Display for EnvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EnvError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compile_errors_print_as_cel_go_prints_them() {
        let e = CompileError::new(
            "a +\n  bé + x",
            vec![
                Issue::new("undeclared reference to 'x'", 12..13),
                Issue::new("past the end", 99..100),
            ],
        );
        assert_eq!(
            e.to_string(),
            "ERROR: <input>:2:8: undeclared reference to 'x'\n |   bé + x\n | .......^\n\
             ERROR: <input>:2:9: past the end\n |   bé + x\n | ........^"
        );
    }
}
