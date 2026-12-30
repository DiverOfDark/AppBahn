//! Restoring data: the paths a template's data can be restored from, and
//! `adopt`, the field of a new instance that restores from one of them
//! instead of starting empty.
//!
//! A template declares its paths in `restoreFrom`: `volume`, a retained
//! volume, `snapshot`, a retained snapshot, and `backup`, the backups its
//! operator writes. A template that restores from `backup` has a slot
//! named `backup`, the place the backups are written to and read from. An
//! instance's `adopt` names one path; one the template does not declare is
//! refused, and `backup` reads the bucket of the instance's own `backup`
//! slot, which must be filled. `adopt` counts only until the instance first
//! renders: afterwards its data is its own.

use appbahn_api::ResourceTemplateSpec;
use serde_json::{Value, json};

use crate::path::at;
use crate::rejection::{Rejection, reason};
use crate::slots;

/// Restoring from a retained volume.
pub const VOLUME: &str = "volume";
/// Restoring from a retained snapshot.
pub const SNAPSHOT: &str = "snapshot";
/// Restoring from the backups of the operator.
pub const BACKUP: &str = "backup";
/// Every path, in the order messages list them.
pub const PATHS: [&str; 3] = [VOLUME, SNAPSHOT, BACKUP];

/// The slot a template that restores from `backup` keeps its backups in.
pub const BACKUP_SLOT: &str = "backup";

/// The reason of the `RequirementsMet=False` condition of an instance
/// whose `adopt` cannot be followed.
pub const INVALID_ADOPT: &str = "InvalidAdopt";

/// The schema of `adopt` in a generated kind: one path at most. `backup`
/// names the instance whose backups to restore; the other paths are kept
/// as given, and refused unless the template declares them.
pub fn schema() -> Value {
    json!({
        "type": "object",
        "description": "Data to restore from instead of starting empty: one of the paths the template restores from. Read only when the instance is first rendered.",
        "maxProperties": 1,
        "x-kubernetes-preserve-unknown-fields": true,
        "properties": {
            BACKUP: {
                "type": "object",
                "description": "Restore the latest backup of another instance, from the bucket of this instance's backup slot.",
                "required": ["instance"],
                "properties": {
                    "instance": {
                        "type": "string",
                        "minLength": 1,
                        "description": "The name of the instance whose backups to restore.",
                    },
                },
            },
        },
    })
}

/// Checks `restoreFrom`: each entry is a path, named once, and `backup`
/// comes with a slot `backup` that is not a list.
pub(crate) fn check(template: &ResourceTemplateSpec) -> Result<(), Rejection> {
    for (i, path) in template.restore_from.iter().enumerate() {
        let invalid = |m: String| {
            Err(Rejection::new(reason::INVALID_RESTORE_FROM, m).at(at!["restoreFrom", i]))
        };
        if !PATHS.contains(&path.as_str()) {
            return invalid(format!(
                "restoreFrom[{i}] is {path:?}, not one of {}",
                PATHS.join(", ")
            ));
        }
        if template.restore_from[..i].contains(path) {
            return invalid(format!("restoreFrom lists {path:?} twice"));
        }
        if path == BACKUP {
            match template.requires.get(BACKUP_SLOT) {
                None => {
                    return invalid(format!(
                        "restoreFrom lists {BACKUP:?}, but the template has no slot {BACKUP_SLOT:?} to keep the backups in"
                    ));
                }
                Some(slot) if slot.multiple => {
                    return invalid(format!(
                        "restoreFrom lists {BACKUP:?}, but the slot {BACKUP_SLOT:?} is a list slot; backups go to one place"
                    ));
                }
                Some(_) => {}
            }
        }
    }
    Ok(())
}

/// The path an instance, as JSON, adopts from, if it names one.
pub fn path(instance: &Value) -> Option<&str> {
    instance["spec"]["adopt"]
        .as_object()
        .and_then(|adopt| adopt.keys().next())
        .map(String::as_str)
}

/// Whether an instance of `template`, as JSON, keeps backups: the template
/// restores from `backup`, and the instance fills its slot `backup`.
pub fn backed_up(template: &ResourceTemplateSpec, instance: &Value) -> bool {
    template.restore_from.iter().any(|p| p == BACKUP)
        && slots::entries(&template.requires, instance)
            .iter()
            .any(|e| e.slot == BACKUP_SLOT)
}

/// Why an instance of `template`, as JSON, cannot be rendered as its
/// `adopt` asks, if it cannot: it names a path the template does not
/// declare, one AppBahn cannot restore from yet, or `backup` while its
/// slot `backup` is empty.
pub fn refusal(template: &ResourceTemplateSpec, instance: &Value) -> Option<String> {
    let path = path(instance)?;
    if !template.restore_from.iter().any(|p| p == path) {
        let declared = if template.restore_from.is_empty() {
            "restores from nothing".to_owned()
        } else {
            format!("restores only from {}", template.restore_from.join(", "))
        };
        return Some(format!(
            "adopt.{path} is not a path this kind's data can be restored from: its template {declared}"
        ));
    }
    if path != BACKUP {
        return Some(format!(
            "adopt.{path}: restoring from a {path} is not supported yet"
        ));
    }
    let filled = slots::entries(&template.requires, instance)
        .iter()
        .any(|e| e.slot == BACKUP_SLOT);
    if !filled {
        return Some(format!(
            "adopt.{BACKUP} restores from the bucket of the slot {BACKUP_SLOT}, which is empty: fill it with the bucket the backups are in"
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(restore_from: Value, requires: Value) -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Db", "plural": "dbs", "version": "v1"},
            "templateVersion": "1.0.0",
            "restoreFrom": restore_from,
            "requires": requires,
        }))
        .expect("a template")
    }

    fn backups() -> ResourceTemplateSpec {
        template(
            json!(["backup"]),
            json!({"backup": {"contract": "s3/v1", "optional": true}}),
        )
    }

    fn instance(spec: Value) -> Value {
        json!({"metadata": {"name": "restored"}, "spec": spec})
    }

    #[test]
    fn restore_from_names_known_paths_once_and_backup_needs_its_slot() {
        let refused = |t: &ResourceTemplateSpec| check(t).expect_err("refused");
        check(&backups()).expect("accepted");
        check(&template(json!(["volume", "snapshot"]), json!({}))).expect("accepted");
        let r = refused(&template(json!(["tape"]), json!({})));
        assert_eq!(r.reason, reason::INVALID_RESTORE_FROM);
        assert!(r.message.contains("\"tape\""), "{r}");
        let r = refused(&template(json!(["volume", "volume"]), json!({})));
        assert!(r.message.contains("twice"), "{r}");
        let r = refused(&template(json!(["backup"]), json!({})));
        assert!(r.message.contains("no slot \"backup\""), "{r}");
        let r = refused(&template(
            json!(["backup"]),
            json!({"backup": {"contract": "s3/v1", "multiple": true}}),
        ));
        assert!(r.message.contains("list slot"), "{r}");
    }

    #[test]
    fn adopt_offers_only_the_paths_the_template_declares() {
        let filled = json!({"backup": {"ref": {"kind": "Bucket", "name": "backups"}}});
        assert_eq!(refusal(&backups(), &instance(json!({}))), None);
        assert_eq!(
            refusal(
                &backups(),
                &instance(
                    json!({"adopt": {"backup": {"instance": "orders-db"}}, "dependencies": filled})
                ),
            ),
            None
        );
        let undeclared = refusal(
            &backups(),
            &instance(json!({"adopt": {"volume": {"name": "pv-1"}}, "dependencies": filled})),
        )
        .expect("refused");
        assert_eq!(
            undeclared,
            "adopt.volume is not a path this kind's data can be restored from: its template restores only from backup"
        );
        let nothing = refusal(
            &template(json!([]), json!({})),
            &instance(json!({"adopt": {"backup": {"instance": "orders-db"}}})),
        )
        .expect("refused");
        assert!(nothing.ends_with("restores from nothing"), "{nothing}");
        let empty = refusal(
            &backups(),
            &instance(json!({"adopt": {"backup": {"instance": "orders-db"}}})),
        )
        .expect("refused");
        assert!(empty.contains("slot backup, which is empty"), "{empty}");
        let volumes = template(json!(["volume"]), json!({}));
        let unsupported = refusal(
            &volumes,
            &instance(json!({"adopt": {"volume": {"name": "pv-1"}}})),
        )
        .expect("refused");
        assert!(unsupported.contains("not supported yet"), "{unsupported}");
    }
}
