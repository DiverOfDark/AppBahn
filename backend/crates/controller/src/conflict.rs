//! Which of several templates claiming one kind keeps it.

use k8s_openapi::jiff::Timestamp;

/// One template's claim on a kind.
#[derive(Clone, Debug)]
pub struct Claim {
    /// The template's name.
    pub name: String,
    /// When the template was created.
    pub created: Option<Timestamp>,
    /// Whether the kind's CRD exists and is labelled as this template's.
    pub owns_crd: bool,
}

/// The template that keeps the kind: the one whose CRD it already is, so a
/// newcomer never takes a kind in use; otherwise the oldest, then the first
/// by name, so every reconcile picks the same one.
pub fn winner(claims: &[Claim]) -> String {
    claims
        .iter()
        .min_by(|a, b| {
            (!a.owns_crd, a.created.is_none(), a.created, &a.name).cmp(&(
                !b.owns_crd,
                b.created.is_none(),
                b.created,
                &b.name,
            ))
        })
        .map(|c| c.name.clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(name: &str, created: i64, owns_crd: bool) -> Claim {
        Claim {
            name: name.into(),
            created: Some(Timestamp::from_second(created).expect("time")),
            owns_crd,
        }
    }

    #[test]
    fn the_owner_of_the_crd_wins_over_an_older_template() {
        assert_eq!(
            winner(&[claim("old", 1, false), claim("owner", 9, true)]),
            "owner"
        );
    }

    #[test]
    fn without_an_owner_the_oldest_wins_then_the_first_by_name() {
        assert_eq!(winner(&[claim("b", 2, false), claim("a", 3, false)]), "b");
        assert_eq!(winner(&[claim("b", 2, false), claim("a", 2, false)]), "a");
    }
}
