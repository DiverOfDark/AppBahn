//! The template a tenancy is checked and rendered as: the instance's
//! manifests, read and never rendered, the claim as one more, the tenancy's
//! manifests, and one per aggregated entry and `gone` holding its value.

use appbahn_api::{ContractRef, Manifest, ResourceTemplateSpec};
use serde_json::{Value, json};

use crate::expr::{self, expressions};
use crate::path::{FieldPath, Step, at};
use crate::rejection::{Rejection, reason};

/// The variable a tenancy's expressions read the claim from.
pub const CLAIM: &str = "claim";

/// The prefix of the ids of the manifests that hold an entry's value or a
/// `gone` expression; no manifest of a tenancy may take it.
const VALUE_PREFIX: &str = "tenancyValue";

/// The apiVersion of the manifests a tenancy's template reads and never
/// renders: the claim, and each value.
const OWN_API_VERSION: &str = "appbahn.cloud/v1alpha1";

/// The id of the manifest that holds the value of aggregate `i`'s entry, or
/// of its `gone`.
pub(crate) fn value_id(i: usize, gone: bool) -> String {
    format!("{VALUE_PREFIX}{i}{}", if gone { "Gone" } else { "Entry" })
}

/// A manifest of the tenancy's template that only holds a value.
fn holding(id: String, value: Value) -> Manifest {
    Manifest {
        id,
        template: json!({
            "apiVersion": OWN_API_VERSION,
            "kind": "TenancyValue",
            "metadata": {"name": "value"},
            "value": value,
        }),
        ..Manifest::default()
    }
}

/// The template a tenancy renders with, or `None` for a template without
/// one: the instance's manifests, the claim, the tenancy's manifests, and a
/// manifest per entry and `gone`; the tenancy's `readyWhen` and outputs,
/// providing its contract.
pub fn spec(template: &ResourceTemplateSpec) -> Option<ResourceTemplateSpec> {
    let tenancy = template.tenancy.as_ref()?;
    let mut manifests = template.manifests.clone();
    manifests.push(Manifest {
        id: CLAIM.to_owned(),
        template: json!({
            "apiVersion": OWN_API_VERSION,
            "kind": "ResourceClaim",
            "metadata": {"name": CLAIM},
        }),
        ..Manifest::default()
    });
    manifests.extend(tenancy.manifests.iter().cloned());
    for (i, aggregate) in tenancy.aggregate.iter().enumerate() {
        manifests.push(holding(value_id(i, false), aggregate.entry.clone()));
        if let Some(gone) = &aggregate.gone {
            manifests.push(holding(value_id(i, true), json!(gone)));
        }
    }
    Some(ResourceTemplateSpec {
        manifests,
        ready_when: tenancy.ready_when.clone(),
        outputs: tenancy.outputs.clone(),
        outputs_from: None,
        provides: vec![tenancy.contract.clone()],
        tenancy: None,
        ..template.clone()
    })
}

/// Where a fault of the tenancy's template is in the template: a path
/// into the tenancy's template, mapped back.
fn place(template: &ResourceTemplateSpec, at: &[Step]) -> Vec<Step> {
    let Some(tenancy) = &template.tenancy else {
        return at.to_vec();
    };
    let own = template.manifests.len();
    match at {
        [Step::Key(m), Step::Index(i), rest @ ..] if m == "manifests" => {
            let i = *i;
            if i < own {
                return at.to_vec();
            }
            if i == own {
                return at!["tenancy"];
            }
            let j = i - own - 1;
            if j < tenancy.manifests.len() {
                let mut path = at!["tenancy", "manifests", j];
                path.extend(rest.iter().cloned());
                return path;
            }
            let mut k = j - tenancy.manifests.len();
            for (a, aggregate) in tenancy.aggregate.iter().enumerate() {
                if k == 0 {
                    let mut path = at!["tenancy", "aggregate", a, "entry"];
                    path.extend(rest.iter().skip(2).cloned());
                    return path;
                }
                k -= 1;
                if aggregate.gone.is_some() {
                    if k == 0 {
                        return at!["tenancy", "aggregate", a, "gone"];
                    }
                    k -= 1;
                }
            }
            at!["tenancy"]
        }
        [Step::Key(f), ..] if f == "provides" => at!["tenancy", "contract"],
        _ => {
            let mut path = at!["tenancy"];
            path.extend(at.iter().cloned());
            path
        }
    }
}

/// The same rejection, about the tenancy: its message says so, without the
/// ids of the manifests that hold values, and its path is in the template.
pub fn within(template: &ResourceTemplateSpec, rejection: Rejection) -> Rejection {
    let mut message = format!("tenancy: {}", rejection.message);
    if let Some(tenancy) = &template.tenancy {
        for i in 0..tenancy.aggregate.len() {
            message = message
                .replace(
                    &format!("manifest {:?}", value_id(i, false)),
                    &format!("aggregate[{i}].entry"),
                )
                .replace(
                    &format!("manifest {:?}", value_id(i, true)),
                    &format!("aggregate[{i}].gone"),
                );
        }
    }
    let at = place(template, &rejection.at);
    Rejection {
        message,
        at,
        ..rejection
    }
}

/// Checks what the tenancy's template does not: its contract, its
/// manifests' ids, and each aggregated list's manifest, field, key and
/// entry.
pub(crate) fn check_shape(template: &ResourceTemplateSpec) -> Result<(), Rejection> {
    let Some(tenancy) = &template.tenancy else {
        return Ok(());
    };
    ContractRef::parse(&tenancy.contract).map_err(|m| {
        Rejection::new(reason::INVALID_CONTRACT, format!("tenancy: {m}"))
            .at(at!["tenancy", "contract"])
    })?;
    let own: Vec<&str> = template.manifests.iter().map(|m| m.id.as_str()).collect();
    let invalid = |at: Vec<Step>, m: String| {
        Err(Rejection::new(reason::INVALID_MANIFEST, format!("tenancy: {m}")).at(at))
    };
    if own.contains(&CLAIM) {
        return invalid(
            at!["manifests"],
            format!(
                "a manifest of a template with a tenancy may not have the id {CLAIM:?}, which tenancy expressions read the claim from"
            ),
        );
    }
    for (j, manifest) in tenancy.manifests.iter().enumerate() {
        let id = manifest.id.as_str();
        if id == CLAIM || own.contains(&id) || id.starts_with(VALUE_PREFIX) {
            return invalid(
                at!["tenancy", "manifests", j, "id"],
                format!(
                    "manifests[{j}].id {id:?} is taken: by the claim, by a manifest of the template, or by the prefix {VALUE_PREFIX}"
                ),
            );
        }
        if manifest.for_each.is_some() {
            return invalid(
                at!["tenancy", "manifests", j, "forEach"],
                format!("manifest {id:?} has forEach; a tenancy renders one object per manifest"),
            );
        }
    }
    for (i, aggregate) in tenancy.aggregate.iter().enumerate() {
        let invalid = |field: &str, m: String| {
            Err(Rejection::new(
                reason::INVALID_MANIFEST,
                format!("tenancy: aggregate[{i}] {m}"),
            )
            .at(at!["tenancy", "aggregate", i, field]))
        };
        match template
            .manifests
            .iter()
            .find(|m| m.id == aggregate.manifest)
        {
            None => {
                return invalid(
                    "manifest",
                    format!(
                        "names the manifest {:?}, which the template does not have",
                        aggregate.manifest
                    ),
                );
            }
            Some(m) if m.for_each.is_some() => {
                return invalid(
                    "manifest",
                    format!(
                        "names the manifest {:?}, which has forEach; a list is aggregated into one object",
                        aggregate.manifest
                    ),
                );
            }
            Some(_) => {}
        }
        if let Err(m) = FieldPath::parse(&aggregate.field) {
            return invalid("field", m);
        }
        if aggregate.key.is_empty() || aggregate.key.contains("${") {
            return invalid(
                "key",
                "has no key: the name of the field that tells entries apart".to_owned(),
            );
        }
        if !aggregate.entry.is_object() {
            return invalid("entry", "has no object as its entry".to_owned());
        }
        if aggregate.absent.as_ref().is_some_and(|a| !a.is_object()) {
            return invalid(
                "absent",
                "has an absent marker that is not an object".to_owned(),
            );
        }
        if let Some(gone) = &aggregate.gone {
            let one = expressions(gone).is_ok_and(|e| {
                e.len() == 1 && gone.trim().starts_with("${") && gone.trim().ends_with('}')
            });
            if !one {
                return invalid(
                    "gone",
                    "is not one expression, ${…}, that gives a bool".to_owned(),
                );
            }
        }
    }
    Ok(())
}

/// Checks what the entries of a tenancy's aggregated lists read, in
/// `spec`, the template the tenancy is checked as.
pub(crate) fn check_aggregates(
    template: &ResourceTemplateSpec,
    spec: &ResourceTemplateSpec,
) -> Result<(), Rejection> {
    let reads = expr::reads(spec).map_err(|r| within(template, r))?;
    for (i, _) in template
        .tenancy
        .iter()
        .flat_map(|t| &t.aggregate)
        .enumerate()
    {
        let id = value_id(i, false);
        let index = spec.manifests.iter().position(|m| m.id == id);
        let other = index
            .and_then(|i| reads.get(i))
            .and_then(|r| r.iter().find(|r| r.as_str() != CLAIM));
        if let Some(other) = other {
            return Err(Rejection::new(
                reason::UNKNOWN_MANIFEST,
                format!(
                    "tenancy: aggregate[{i}].entry reads {other:?}; an entry reads only claim, params and resource, as it is rendered into the instance's own object"
                ),
            )
            .at(at!["tenancy", "aggregate", i, "entry"]));
        }
    }
    Ok(())
}
