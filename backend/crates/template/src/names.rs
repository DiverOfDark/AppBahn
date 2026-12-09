//! The names of the objects AppBahn generates besides a template's own:
//! unique, the same on every render, and never longer than the API server
//! allows.

/// The longest generated name: the limit of a label value, a DNS label and
/// most object names.
pub const MAX_NAME: usize = 63;

/// The binding Secret of an instance for a contract:
/// `<instance>-<contract>-binding`, such as `orders-db-postgresql-binding`.
/// Named after the contract, not the kind, so the name outlives a move to
/// another kind.
pub fn binding_secret(instance: &str, contract: &str) -> String {
    shorten(&format!("{instance}-{contract}-binding"), MAX_NAME)
}

/// `name` when it is at most `limit` characters long; otherwise its start
/// and end with the middle replaced by a short hash of the whole name, so
/// two long names stay apart and the same name always shortens the same way.
pub fn shorten(name: &str, limit: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= limit {
        return name.to_owned();
    }
    let hash = format!("{:08x}", fnv1a(name) & 0xffff_ffff);
    let keep = limit.saturating_sub(hash.len() + 2);
    let tail = keep / 2;
    let head = keep - tail;
    let separator = |c: &char| *c == '-' || *c == '.';
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!(
        "{}-{hash}-{}",
        start.trim_end_matches(|c| separator(&c)),
        end.trim_start_matches(|c| separator(&c))
    )
}

/// The 64-bit FNV-1a hash: small, stable across releases and platforms.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_name_is_kept() {
        assert_eq!(
            binding_secret("orders-db", "postgresql"),
            "orders-db-postgresql-binding"
        );
    }

    #[test]
    fn a_long_name_has_its_middle_replaced_by_a_hash_and_stays_the_same() {
        let long = "orders-database-for-the-shop-checkout-and-the-payments-api";
        let name = binding_secret(long, "postgresql");
        assert_eq!(name.len(), MAX_NAME);
        assert!(name.starts_with("orders-database-for-the-sho-"), "{name}");
        assert!(name.ends_with("-postgresql-binding"), "{name}");
        assert_eq!(name, binding_secret(long, "postgresql"));
        let other = binding_secret(&format!("{long}x"), "postgresql");
        assert_ne!(name, other, "two long names stay apart");
        assert_eq!(other.len(), MAX_NAME);
    }

    #[test]
    fn no_part_of_a_shortened_name_starts_or_ends_with_a_separator() {
        let name = shorten(&format!("{}-{}", "a".repeat(26), "b".repeat(60)), 63);
        assert!(!name.contains("--"), "{name}");
        let dotted = shorten(&format!("{}.{}", "a".repeat(26), "b".repeat(60)), 63);
        assert!(!dotted.contains(".-"), "{dotted}");
    }
}
