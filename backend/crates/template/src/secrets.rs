//! Secret values stay in Secrets.
//!
//! A value is secret when an expression reads it with `secret()`, from a
//! Secret the template renders, from a field a manifest lists under
//! `inlineSecrets`, from a secret parameter or an object that holds one,
//! or from `expand(…)`, which may write outputs into its values; testing
//! whether a secret parameter is set, as `has(params.password)` does, reads
//! nothing of it. An output is secret when a contract the template provides marks
//! its key, or when it reads a secret value. `digest(…)` of any value is not
//! secret.
//!
//! The check traces every expression. A secret value may land only in a
//! Secret's `data` or `stringData`, or in a field of an operator's custom
//! resource spec the manifest lists under `inlineSecrets`; never in a
//! ConfigMap, an annotation, a reference to a Secret or another spec. A read
//! of an object that holds a secret field, such as `db.spec` when
//! `spec.password` is secret, is a read of a secret value. An
//! output a contract marks secret must read a secret value, so that value
//! was never kept outside a Secret on its way.

use std::collections::{BTreeMap, BTreeSet};

use appbahn_api::{ContractKey, ContractRef, ContractSpec, Manifest, ResourceTemplateSpec};
use appbahn_cel::{Read, reads, reads_past_keys};

use crate::expr::{expressions, is_call};
use crate::mapping::{EXPAND_FUNCTION, is_digest};
use crate::path::{FieldPath, Step, at, show, strings};
use crate::rejection::{Rejection, reason};

/// The function that reads a Secret's keys: `secret(name)`.
pub const SECRET_FUNCTION: &str = "secret";

/// Whether `path` leads to an object that holds `field`: `spec` holds
/// `spec.password`.
fn holds(path: &[Step], field: &FieldPath) -> bool {
    path.len() < field.segments().len()
        && path
            .iter()
            .zip(field.segments())
            .all(|(s, f)| matches!(s, Step::Key(k) if k == f))
}

/// Whether `path` starts with the names of `prefix`.
fn starts_with(path: &[Step], prefix: &FieldPath) -> bool {
    prefix.segments().len() <= path.len()
        && prefix
            .segments()
            .iter()
            .zip(path)
            .all(|(p, s)| matches!(s, Step::Key(k) if k == p))
}

/// Whether a manifest renders a Secret.
pub(crate) fn is_secret(manifest: &Manifest) -> bool {
    manifest.template["apiVersion"] == "v1" && manifest.template["kind"] == "Secret"
}

/// Whether a manifest renders an operator's custom resource: a kind of a
/// group with a dot that is not one of Kubernetes' own.
fn is_custom_resource(manifest: &Manifest) -> bool {
    let api_version = manifest.template["apiVersion"].as_str().unwrap_or_default();
    match api_version.split_once('/') {
        Some((group, _)) => group.contains('.') && group != "k8s.io" && !group.ends_with(".k8s.io"),
        None => false,
    }
}

/// Whether a manifest may list `path` under `inlineSecrets`: a field of an
/// operator's custom resource spec.
fn may_inline(manifest: &Manifest, path: &FieldPath) -> bool {
    is_custom_resource(manifest) && path.segments().first().is_some_and(|s| s == "spec")
}

/// What makes values secret in a template.
pub(crate) struct Tracer<'a> {
    manifests: BTreeMap<&'a str, (&'a Manifest, Vec<FieldPath>)>,
    /// The paths of the secret parameters.
    parameters: Vec<Vec<String>>,
}

impl<'a> Tracer<'a> {
    pub(crate) fn new(spec: &'a ResourceTemplateSpec) -> Tracer<'a> {
        let manifests = spec
            .manifests
            .iter()
            .map(|m| {
                let inline = m
                    .inline_secrets
                    .iter()
                    .filter_map(|p| FieldPath::parse(p).ok())
                    .filter(|p| may_inline(m, p))
                    .collect();
                (m.id.as_str(), (m, inline))
            })
            .collect();
        let parameters = spec
            .parameters
            .as_ref()
            .map(crate::parameters::secret_parameters)
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.path)
            .collect();
        Tracer {
            manifests,
            parameters,
        }
    }

    /// Where an expression reads a secret value from, if it reads one:
    /// `secret()`, `the Secret of manifest "pw"` or `manifest "db" at
    /// spec.password`.
    pub(crate) fn source(&self, expr: &str) -> Option<String> {
        // A digest shows nothing of what it reads.
        if is_digest(expr) {
            return None;
        }
        if is_call(expr, SECRET_FUNCTION) {
            return Some("secret()".to_owned());
        }
        if is_call(expr, EXPAND_FUNCTION) {
            return Some("expand(), whose values may hold any output".to_owned());
        }
        // A secret parameter, or an object that holds one; testing whether
        // one is set reads nothing of it.
        for read in reads_past_keys(expr) {
            if read.root != "params" || read.counted {
                continue;
            }
            if let Some(parameter) = self
                .parameters
                .iter()
                .find(|p| crate::parameters::reaches(&read.path, p))
            {
                return Some(format!("the secret parameter {}", parameter.join(".")));
            }
        }
        for (root, path) in reads(expr) {
            let Some((manifest, inline)) = self.manifests.get(root) else {
                continue;
            };
            let path: Vec<Step> = path
                .into_iter()
                .skip(usize::from(manifest.for_each.is_some()))
                .map(Step::Key)
                .collect();
            let in_data = path
                .first()
                .is_none_or(|s| matches!(s, Step::Key(k) if k == "data" || k == "stringData"));
            if is_secret(manifest) && in_data {
                return Some(format!("the Secret of manifest {root:?}"));
            }
            // The field itself, a field in it, or an object that holds it.
            if let Some(field) = inline
                .iter()
                .find(|p| starts_with(&path, p) || holds(&path, p))
            {
                return Some(format!("manifest {root:?} at {field}"));
            }
        }
        None
    }

    /// Whether a secret value may land at `path` of the manifest's object.
    fn may_hold(&self, manifest: &Manifest, path: &[Step]) -> bool {
        let in_data =
            matches!(path.first(), Some(Step::Key(k)) if k == "data" || k == "stringData");
        let inline = self
            .manifests
            .get(manifest.id.as_str())
            .is_some_and(|(_, inline)| inline.iter().any(|p| starts_with(path, p)));
        (is_secret(manifest) && in_data) || inline
    }
}

fn outside(message: String, at: Vec<Step>) -> Rejection {
    Rejection::new(reason::SECRET_OUTSIDE_SECRET, message).at(at)
}

/// Checks that no manifest puts a secret value outside a Secret, and that
/// each lists under `inlineSecrets` only fields of an operator's custom
/// resource spec.
pub(crate) fn check(spec: &ResourceTemplateSpec) -> Result<(), Rejection> {
    let tracer = Tracer::new(spec);
    for (i, manifest) in spec.manifests.iter().enumerate() {
        let id = &manifest.id;
        for (j, listed) in manifest.inline_secrets.iter().enumerate() {
            let place = at!["manifests", i, "inlineSecrets", j];
            let path = FieldPath::parse(listed).map_err(|m| {
                Rejection::new(
                    reason::INVALID_MANIFEST,
                    format!("manifest {id:?} inlineSecrets {m}"),
                )
                .at(place.clone())
            })?;
            if !may_inline(manifest, &path) {
                return Err(outside(
                    format!(
                        "manifest {id:?} lists {listed} under inlineSecrets, but only a field of an operator's custom resource spec may hold a secret value inline, never a ConfigMap's field, an annotation or a built-in kind's field"
                    ),
                    place,
                ));
            }
        }
        held_outside(
            &tracer,
            i,
            manifest,
            |expr| tracer.source(expr),
            ", and a secretKeyRef only names a Secret and its key. For an operator that takes a credential only in its custom resource's spec, list that field under the manifest's inlineSecrets",
        )?;
    }
    Ok(())
}

/// Refuses the manifest at `i` when an expression puts a secret value
/// outside a Secret: `source` says where an expression's value comes from
/// when it is secret, and `hint` ends the message.
fn held_outside(
    tracer: &Tracer,
    i: usize,
    manifest: &Manifest,
    source: impl Fn(&str) -> Option<String>,
    hint: &str,
) -> Result<(), Rejection> {
    for (path, text) in strings(&manifest.template) {
        for expr in expressions(&text).unwrap_or_default() {
            if let Some(source) = source(expr)
                && !tracer.may_hold(manifest, &path)
            {
                let mut place = at!["manifests", i, "template"];
                place.extend(path.iter().cloned());
                return Err(outside(
                    format!(
                        "manifest {:?} at {} holds a secret value, read from {source}; a secret value may land only in a Secret's data or stringData{hint}",
                        manifest.id,
                        show(&path)
                    ),
                    place,
                ));
            }
        }
    }
    Ok(())
}

/// Checks that no manifest puts a value `secret` calls secret outside a
/// Secret: it takes the manifest and a read of an expression, as
/// [`reads_past_keys`] finds it, and says where the value comes from when
/// it is secret.
pub(crate) fn check_reads(
    spec: &ResourceTemplateSpec,
    secret: impl Fn(&Manifest, &Read) -> Option<String>,
) -> Result<(), Rejection> {
    let tracer = Tracer::new(spec);
    for (i, manifest) in spec.manifests.iter().enumerate() {
        let source = |expr: &str| {
            if is_digest(expr) {
                return None;
            }
            reads_past_keys(expr)
                .iter()
                .find_map(|read| secret(manifest, read))
        };
        held_outside(&tracer, i, manifest, source, "")?;
    }
    Ok(())
}

/// The outputs that read a secret value, whatever their contracts say. An
/// output that reads a slot's outputs, or a referenced resource's, counts
/// as one, as any of them may be secret, and so does one that may reach
/// them through a key it computes or by reading the whole slot.
pub(crate) fn reading_secrets(spec: &ResourceTemplateSpec) -> BTreeSet<String> {
    let tracer = Tracer::new(spec);
    let referenced = spec
        .parameters
        .as_ref()
        .map(crate::refs::contracts)
        .unwrap_or_default();
    let reads_slot = |e: &str| {
        reads(e)
            .iter()
            .any(|(root, path)| *root == crate::slots::DEPS && path.iter().any(|p| p == "outputs"))
            || reads_past_keys(e).iter().any(|r| {
                !crate::slots::reached(&spec.requires, None, r).is_empty()
                    || !crate::refs::reached(&referenced, r).is_empty()
            })
    };
    spec.outputs
        .iter()
        .filter(|(_, text)| {
            expressions(text)
                .unwrap_or_default()
                .iter()
                .any(|e| tracer.source(e).is_some() || reads_slot(e))
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// The contracts a template provides, by reference, found with `find`, which
/// takes a `Contract` object's name.
pub fn contracts<'c>(
    spec: &ResourceTemplateSpec,
    find: impl Fn(&str) -> Option<&'c ContractSpec>,
) -> Result<Vec<(ContractRef, &'c ContractSpec)>, Rejection> {
    let mut out = Vec::new();
    for (i, text) in spec.provides.iter().enumerate() {
        let contract = ContractRef::parse(text).map_err(|m| {
            Rejection::new(reason::INVALID_CONTRACT, format!("provides {m}")).at(at!["provides", i])
        })?;
        let Some(found) = find(&contract.object_name()) else {
            return Err(Rejection::new(
                reason::UNKNOWN_CONTRACT,
                format!(
                    "the template provides {contract}, but there is no Contract {}",
                    contract.object_name()
                ),
            )
            .at(at!["provides", i]));
        };
        out.push((contract, found));
    }
    Ok(out)
}

/// The output keys that are secret: those a provided contract marks, and
/// those that read a secret value.
pub fn secret_outputs(
    spec: &ResourceTemplateSpec,
    contracts: &[(ContractRef, &ContractSpec)],
) -> BTreeSet<String> {
    let mut keys = reading_secrets(spec);
    for (_, contract) in contracts {
        keys.extend(
            contract
                .keys
                .iter()
                .filter(|k| k.secret && spec.outputs.contains_key(&k.name))
                .map(|k| k.name.clone()),
        );
    }
    keys
}

/// Whether the template must write the contract key `key`: always, unless
/// the key is required only `when` other keys have some value, and the
/// template writes one of those keys as plain text with another value.
fn required(spec: &ResourceTemplateSpec, key: &ContractKey) -> bool {
    key.when
        .iter()
        .all(|(other, value)| match spec.outputs.get(other) {
            Some(text) if expressions(text).is_ok_and(|e| e.is_empty()) => text == value,
            _ => true,
        })
}

/// Checks a template against the contracts it provides, found with `find`
/// by `Contract` object name: each exists, the outputs have every key each
/// requires, and every key a contract marks secret reads a secret value.
pub fn check_provides<'c>(
    spec: &ResourceTemplateSpec,
    find: impl Fn(&str) -> Option<&'c ContractSpec>,
) -> Result<(), Rejection> {
    let contracts = contracts(spec, find)?;
    for (i, (contract, found)) in contracts.iter().enumerate() {
        if let Some(key) = found
            .keys
            .iter()
            .find(|k| !spec.outputs.contains_key(&k.name) && required(spec, k))
        {
            return Err(Rejection::new(
                reason::MISSING_OUTPUT,
                format!(
                    "the template provides {contract}, which requires the output {:?}, but has no such output",
                    key.name
                ),
            )
            .at(at!["provides", i]));
        }
    }
    let tracer = Tracer::new(spec);
    for (contract, found) in &contracts {
        for key in found.keys.iter().filter(|k| k.secret) {
            let Some(text) = spec.outputs.get(&key.name) else {
                continue;
            };
            let exprs = expressions(text).unwrap_or_default();
            if exprs.iter().any(|e| tracer.source(e).is_some()) {
                continue;
            }
            let from = exprs
                .iter()
                .flat_map(|e| reads(e))
                .find_map(|(root, path)| {
                    let field = if path.is_empty() {
                        root.to_owned()
                    } else {
                        format!("{root}.{}", path.join("."))
                    };
                    if let Some((manifest, _)) = tracer.manifests.get(root) {
                        let kind = manifest.template["kind"].as_str().unwrap_or("object");
                        Some(format!("{field}, a field of a {kind}"))
                    } else if root == "params" || root == "resource" {
                        Some(format!("{field}, a field of the instance"))
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| "the template itself".to_owned());
            return Err(outside(
                format!(
                    "output {:?} is secret in the contract {contract}, but its value comes from {from}, which is not a Secret; read it with secret() from a Secret a rendered object owns, or from a Secret the template renders",
                    key.name
                ),
                at!["outputs", &key.name],
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn template(manifests: Value, outputs: Value) -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Db", "plural": "dbs", "version": "v1"},
            "templateVersion": "1.0.0",
            "parameters": {"type": "object", "properties": {"password": {"type": "string"}}},
            "manifests": manifests,
            "provides": ["toy/v1"],
            "outputs": outputs,
        }))
        .expect("a template")
    }

    fn toy() -> ContractSpec {
        serde_json::from_value(json!({"keys": [
            {"name": "host"}, {"name": "port"}, {"name": "password", "secret": true},
        ]}))
        .expect("a contract")
    }

    fn server() -> Value {
        json!({"id": "server", "template": {
            "apiVersion": "v1", "kind": "ConfigMap",
            "metadata": {"name": "${resource.metadata.name}"},
            "data": {"port": "5432", "password": "${params.password}"},
        }})
    }

    fn outputs(password: &str) -> Value {
        json!({"host": "${resource.metadata.name}", "port": "${server.data.port}", "password": password})
    }

    fn rejected(spec: &ResourceTemplateSpec) -> Rejection {
        crate::check(spec)
            .and_then(|_| check_provides(spec, |n| (n == "toy-v1").then_some(&*TOY)))
            .expect_err("rejected")
    }

    static TOY: std::sync::LazyLock<ContractSpec> = std::sync::LazyLock::new(toy);

    #[test]
    fn a_template_missing_a_key_of_its_contract_is_rejected_naming_the_key() {
        let reading = "${secret(resource.metadata.name + '-app').password}";
        let complete = template(json!([server()]), outputs(reading));
        crate::check(&complete).expect("accepted alone");
        check_provides(&complete, |n| (n == "toy-v1").then_some(&*TOY)).expect("accepted");

        let mut missing = complete.clone();
        missing.outputs.remove("port");
        let r = rejected(&missing);
        assert_eq!(r.reason, reason::MISSING_OUTPUT);
        assert!(r.message.contains("\"port\""), "{r}");

        let r = check_provides(&complete, |_| None).expect_err("no contract");
        assert_eq!(r.reason, reason::UNKNOWN_CONTRACT);
        assert!(r.message.contains("toy-v1"), "{r}");

        let secret = secret_outputs(
            &complete,
            &contracts(&complete, |_| Some(&*TOY)).expect("found"),
        );
        assert_eq!(secret.into_iter().collect::<Vec<_>>(), ["password"]);
    }

    #[test]
    fn a_key_required_when_another_has_a_value_is_required_unless_written_otherwise() {
        let s3: ContractSpec = serde_json::from_value(json!({"keys": [
            {"name": "host"},
            {"name": "authMode"},
            {"name": "password", "secret": true, "when": {"authMode": "keys"}},
        ]}))
        .expect("a contract");
        let check = |auth_mode: &str, password: Option<&str>| {
            let mut spec = template(json!([server()]), outputs(READ));
            spec.outputs.insert("authMode".into(), auth_mode.into());
            spec.outputs.remove("port");
            match password {
                Some(p) => spec.outputs.insert("password".into(), p.into()),
                None => spec.outputs.remove("password"),
            };
            check_provides(&spec, |_| Some(&s3))
        };
        // authMode keys: the password is required, and secret.
        let r = check("keys", None).expect_err("no password");
        assert_eq!(r.reason, reason::MISSING_OUTPUT);
        assert!(r.message.contains("\"password\""), "{r}");
        check("keys", Some(READ)).expect("accepted with the password");
        let r = check("keys", Some("${params.password}")).expect_err("not secret");
        assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET, "{r}");
        // Another authMode, written as plain text: no password needed.
        check("iam", None).expect("accepted without the password");
        // An authMode computed at render time: the password is required.
        check("${params.password}", None).expect_err("may be keys");
    }

    fn with_manifest(manifest: Value) -> ResourceTemplateSpec {
        template(
            json!([server(), manifest]),
            outputs("${secret(resource.metadata.name + '-app').password}"),
        )
    }

    const READ: &str = "${secret(resource.metadata.name + '-app').password}";

    #[test]
    fn a_secret_value_outside_a_secret_is_rejected_naming_the_field() {
        let cases = [
            (
                json!({"id": "config", "template": {"apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "c"}, "data": {"password": READ}}}),
                "manifest \"config\" at data.password",
            ),
            (
                json!({"id": "app", "template": {"apiVersion": "apps/v1", "kind": "Deployment",
                    "metadata": {"name": "a", "annotations": {"example.com/pw": READ}}}}),
                "manifest \"app\" at metadata.annotations['example.com/pw']",
            ),
            (
                json!({"id": "db", "template": {"apiVersion": "db.example.com/v1", "kind": "Database",
                    "metadata": {"name": "d"}, "spec": {"auth": {"password": READ}}}}),
                "manifest \"db\" at spec.auth.password",
            ),
            (
                json!({"id": "copy", "template": {"apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "c"}, "data": {"pw": "${pw.data.password}"}}}),
                "manifest \"copy\" at data.pw",
            ),
            (
                json!({"id": "escaped", "template": {"apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "c"}, "data": {"pw": "${pw['d\\u0061ta'].password}"}}}),
                "manifest \"escaped\" at data.pw",
            ),
        ];
        for (manifest, field) in cases {
            let mut spec = with_manifest(manifest);
            spec.manifests.push(
                serde_json::from_value(
                    json!({"id": "pw", "template": {"apiVersion": "v1", "kind": "Secret",
                    "metadata": {"name": "p"}, "stringData": {"password": READ}}}),
                )
                .expect("a manifest"),
            );
            let r = rejected(&spec);
            assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET, "{field}: {r}");
            assert!(r.message.contains(field), "{field}: {r}");
        }

        let exception = |manifest: Value| {
            let mut spec = with_manifest(manifest);
            spec.manifests[1].inline_secrets = vec!["spec.auth.password".to_owned()];
            spec
        };
        let cr = exception(
            json!({"id": "db", "template": {"apiVersion": "db.example.com/v1", "kind": "Database",
            "metadata": {"name": "d"}, "spec": {"auth": {"password": READ}}}}),
        );
        crate::check(&cr).expect("an operator's spec field listed as an exception");

        let mut config = with_manifest(
            json!({"id": "config", "template": {"apiVersion": "v1", "kind": "ConfigMap",
            "metadata": {"name": "c"}, "data": {"password": READ}}}),
        );
        config.manifests[1].inline_secrets = vec!["data.password".to_owned()];
        let r = rejected(&config);
        assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET);
        assert!(r.message.contains("data.password"), "{r}");

        let mut annotated = with_manifest(
            json!({"id": "db", "template": {"apiVersion": "db.example.com/v1", "kind": "Database",
            "metadata": {"name": "d", "annotations": {"pw": READ}}}}),
        );
        annotated.manifests[1].inline_secrets = vec!["metadata.annotations.pw".to_owned()];
        let r = rejected(&annotated);
        assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET);
        assert!(r.message.contains("metadata.annotations.pw"), "{r}");
    }

    #[test]
    fn a_secret_parameter_outside_a_secret_is_rejected_naming_the_field() {
        let with = |manifest: Value| -> ResourceTemplateSpec {
            serde_json::from_value(json!({
                "crd": {"group": "templates.example.com", "kind": "App", "plural": "apps", "version": "v1"},
                "templateVersion": "1.0.0",
                "parameters": {"type": "object", "properties": {
                    "source": {"type": "object", "properties": {
                        "url": {"type": "string"},
                        "password": {"type": "string", "x-appbahn-secret": true},
                    }},
                }},
                "manifests": [manifest],
            }))
            .expect("a template")
        };
        let cases = [
            (
                json!({"id": "config", "template": {"apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "c"}, "data": {"pw": "${params.source.password}"}}}),
                "manifest \"config\" at data.pw",
            ),
            (
                json!({"id": "app", "template": {"apiVersion": "apps/v1", "kind": "Deployment",
                    "metadata": {"name": "a", "annotations": {"example.com/pw": "${params.?source.?password.orValue('')}"}}}}),
                "manifest \"app\" at metadata.annotations['example.com/pw']",
            ),
            (
                json!({"id": "repo", "template": {"apiVersion": "git.example.com/v1", "kind": "Repo",
                    "metadata": {"name": "r"}, "spec": {"source": "${params.source}"}}}),
                "manifest \"repo\" at spec.source",
            ),
        ];
        for (manifest, field) in cases {
            let r = crate::check(&with(manifest)).expect_err("rejected");
            assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET, "{field}: {r}");
            assert!(r.message.contains(field), "{field}: {r}");
            assert!(
                r.message.contains("the secret parameter source.password"),
                "{field}: {r}"
            );
        }
        // Into a Secret, its digest anywhere, and whether it is set
        // anywhere: none shows the value.
        crate::check(&with(
            json!({"id": "git", "template": {"apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": "g"}, "stringData": {"password": "${params.source.password}"}}}),
        ))
        .expect("into a Secret");
        crate::check(&with(json!({"id": "repo", "template": {"apiVersion": "git.example.com/v1", "kind": "Repo",
            "metadata": {"name": "r", "annotations": {"hash": "${digest(params.source)}"}},
            "spec": {"url": "${params.source.url}",
                "secretRef": "${has(params.source.password) ? optional.of({'name': 'g'}) : optional.none()}"}}})))
        .expect("a digest, a field beside it and whether it is set");
    }

    #[test]
    fn a_secret_value_may_land_in_a_secret_and_a_reference_names_it() {
        let spec = with_manifest(
            json!({"id": "pw", "template": {"apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": "p"}, "stringData": {"password": READ}, "data": {"copy": READ}}}),
        );
        crate::check(&spec).expect("into a Secret");
        let reference = |name: &str| {
            let mut spec = with_manifest(
                json!({"id": "app", "template": {"apiVersion": "apps/v1", "kind": "Deployment",
                "metadata": {"name": "a"}, "spec": {"template": {"spec": {"containers": [{"name": "a",
                    "env": [{"name": "X", "valueFrom": {"secretKeyRef": {"name": name, "key": "password"}}}]}]}}}}}),
            );
            spec.manifests.push(
                serde_json::from_value(
                    json!({"id": "pw", "template": {"apiVersion": "v1", "kind": "Secret",
                    "metadata": {"name": "p"}, "stringData": {"password": READ}}}),
                )
                .expect("a manifest"),
            );
            spec
        };
        crate::check(&reference("${pw.metadata.name}")).expect("a secretKeyRef naming a Secret");

        // A secret value is never a reference's name or key, nor anything
        // else under a field called secretKeyRef.
        let r = rejected(&reference(READ));
        assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET);
        assert!(r.message.contains("secretKeyRef.name"), "{r}");
        let config = with_manifest(
            json!({"id": "config", "template": {"apiVersion": "v1", "kind": "ConfigMap",
            "metadata": {"name": "c"}, "data": {"secretKeyRef": READ}}}),
        );
        let r = rejected(&config);
        assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET);
        assert!(r.message.contains("data.secretKeyRef"), "{r}");
    }

    #[test]
    fn reading_an_object_that_holds_an_inline_secret_reads_a_secret_value() {
        let db = json!({"id": "db", "template": {"apiVersion": "db.example.com/v1", "kind": "Database",
            "metadata": {"name": "d"}, "spec": {"auth": {"password": READ}, "port": 5432}}});
        let leak = |expr: &str| {
            let mut spec = with_manifest(db.clone());
            spec.manifests[1].inline_secrets = vec!["spec.auth.password".to_owned()];
            spec.manifests.push(
                serde_json::from_value(
                    json!({"id": "copy", "template": {"apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "c"}, "data": {"x": expr}}}),
                )
                .expect("a manifest"),
            );
            spec
        };
        crate::check(&leak("${string(db.spec.port)}")).expect("a field beside the secret one");
        for expr in [
            "${[db.spec][0].auth.password}",
            "${db.spec.auth['pass' + 'word']}",
            "${string(db)}",
        ] {
            let r = rejected(&leak(expr));
            assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET, "{expr}: {r}");
            assert!(r.message.contains("spec.auth.password"), "{expr}: {r}");
        }
    }

    #[test]
    fn a_secret_output_read_from_outside_a_secret_is_rejected() {
        let spec = template(json!([server()]), outputs("${server.data.password}"));
        let r = rejected(&spec);
        assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET);
        assert!(r.message.contains("output \"password\""), "{r}");
        assert!(
            r.message
                .contains("server.data.password, a field of a ConfigMap"),
            "{r}"
        );

        let spec = template(json!([server()]), outputs("${params.password}"));
        let r = rejected(&spec);
        assert!(
            r.message
                .contains("params.password, a field of the instance"),
            "{r}"
        );

        let mut spec = template(
            json!([server(), {"id": "db", "template": {"apiVersion": "db.example.com/v1", "kind": "Database",
                "metadata": {"name": "d"}, "spec": {"password": READ}}}]),
            outputs("${db.spec.password}"),
        );
        spec.manifests[1].inline_secrets = vec!["spec.password".to_owned()];
        crate::check(&spec).expect("accepted");
        check_provides(&spec, |_| Some(&*TOY)).expect("read from a listed field");
    }

    #[test]
    fn secret_is_not_read_by_ready_when_or_for_each() {
        let mut spec = template(json!([server()]), outputs(READ));
        spec.ready_when = Some("${secret('x').ready == 'true'}".to_owned());
        assert_eq!(rejected(&spec).reason, reason::INVALID_EXPRESSION);
    }
}
