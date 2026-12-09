//! Kubernetes' format library: `format.named(string)`, the constants
//! `format.dns1123Label()` and so on, and `<format>.validate(string)`, which
//! returns no value when the string is valid and the list of Kubernetes'
//! validation messages when it is not.
//!
//! The messages are those of the apimachinery version Kubernetes builds with:
//! the DNS name formats report lengths in "characters", the label key and
//! label value formats (`qualifiedName`, `labelValue`) in "bytes".
//!
//! Equality: Kubernetes compares two formats by name; the derived
//! `PartialEq` here does the same.

use std::sync::LazyLock;

use regex::bytes::Regex;

use super::url::parse_request_uri;

const DNS1123_LABEL_FMT: &str = "[a-z0-9]([-a-z0-9]*[a-z0-9])?";
const DNS1123_LABEL_ERR: &str = "a lowercase RFC 1123 label must consist of lower case alphanumeric characters or '-', and must start and end with an alphanumeric character";
const DNS1123_SUBDOMAIN_ERR: &str = "a lowercase RFC 1123 subdomain must consist of lower case alphanumeric characters, '-' or '.', and must start and end with an alphanumeric character";
const DNS1035_LABEL_FMT: &str = "[a-z]([-a-z0-9]*[a-z0-9])?";
const DNS1035_LABEL_ERR: &str = "a DNS-1035 label must consist of lower case alphanumeric characters or '-', start with an alphabetic character, and end with an alphanumeric character";
const LABEL_KEY_ERR: &str = "must consist of alphanumeric characters, '-', '_' or '.', and must start and end with an alphanumeric character";
const LABEL_VALUE_ERR: &str = "a valid label must be an empty string or consist of alphanumeric characters, '-', '_' or '.', and must start and end with an alphanumeric character";

fn dns1123_subdomain_fmt() -> String {
    format!("{DNS1123_LABEL_FMT}(\\.{DNS1123_LABEL_FMT})*")
}

fn label_key_fmt() -> &'static str {
    "([A-Za-z0-9][-A-Za-z0-9_.]*)?[A-Za-z0-9]"
}

fn label_value_fmt() -> String {
    format!("({})?", label_key_fmt())
}

fn anchored(re: &str) -> Regex {
    Regex::new(&format!("^{re}$")).unwrap_or_else(|e| panic!("invalid built-in regex {re}: {e}"))
}

static DNS1123_LABEL_RE: LazyLock<Regex> = LazyLock::new(|| anchored(DNS1123_LABEL_FMT));
static DNS1123_SUBDOMAIN_RE: LazyLock<Regex> = LazyLock::new(|| anchored(&dns1123_subdomain_fmt()));
static DNS1035_LABEL_RE: LazyLock<Regex> = LazyLock::new(|| anchored(DNS1035_LABEL_FMT));
static LABEL_KEY_RE: LazyLock<Regex> = LazyLock::new(|| anchored(label_key_fmt()));
static LABEL_VALUE_RE: LazyLock<Regex> = LazyLock::new(|| anchored(&label_value_fmt()));
static UUID_RE: LazyLock<Regex> = LazyLock::new(|| {
    anchored("(?i)[0-9a-f]{8}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{12}")
});
static BASE64_RE: LazyLock<Regex> = LazyLock::new(|| {
    anchored("(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=|[A-Za-z0-9+/]{4})")
});
static TIME_RE: LazyLock<Regex> = LazyLock::new(|| {
    anchored("([0-9]{2}):([0-9]{2}):([0-9]{2})(.[0-9]+)?(z|([+-][0-9]{2}:[0-9]{2}))")
});

/// Kubernetes' `RegexError`.
fn regex_error(msg: &str, re: &str, examples: &[&str]) -> String {
    if examples.is_empty() {
        return format!("{msg} (regex used for validation is '{re}')");
    }
    let mut out = format!("{msg} (e.g. ");
    for (i, e) in examples.iter().enumerate() {
        if i > 0 {
            out.push_str(" or ");
        }
        out.push('\'');
        out.push_str(e);
        out.push_str("', ");
    }
    out.push_str("regex used for validation is '");
    out.push_str(re);
    out.push_str("')");
    out
}

/// `MaxLenError` of `k8s.io/apimachinery/pkg/util/validation`.
fn max_len_chars(n: usize) -> String {
    format!("must be no more than {n} characters")
}

/// `MaxLenError` of `k8s.io/apimachinery/pkg/api/validate/content`.
fn max_len_bytes(n: usize) -> String {
    format!("must be no more than {n} bytes")
}

/// `IsDNS1123Label`.
fn is_dns1123_label(v: &[u8]) -> Vec<String> {
    let mut errs = Vec::new();
    if v.len() > 63 {
        errs.push(max_len_chars(63));
    }
    if !DNS1123_LABEL_RE.is_match(v) {
        if DNS1123_SUBDOMAIN_RE.is_match(v) {
            errs.push("must not contain dots".to_owned());
        } else {
            errs.push(regex_error(
                DNS1123_LABEL_ERR,
                DNS1123_LABEL_FMT,
                &["my-name", "123-abc"],
            ));
        }
    }
    errs
}

/// `IsDNS1123Subdomain`; `max_len` picks the message variant.
fn is_dns1123_subdomain(v: &[u8], max_len: fn(usize) -> String) -> Vec<String> {
    let mut errs = Vec::new();
    if v.len() > 253 {
        errs.push(max_len(253));
    }
    if !DNS1123_SUBDOMAIN_RE.is_match(v) {
        errs.push(regex_error(
            DNS1123_SUBDOMAIN_ERR,
            &dns1123_subdomain_fmt(),
            &["example.com"],
        ));
    }
    errs
}

/// `IsDNS1035Label`.
fn is_dns1035_label(v: &[u8]) -> Vec<String> {
    let mut errs = Vec::new();
    if v.len() > 63 {
        errs.push(max_len_chars(63));
    }
    if !DNS1035_LABEL_RE.is_match(v) {
        errs.push(regex_error(
            DNS1035_LABEL_ERR,
            DNS1035_LABEL_FMT,
            &["my-name", "abc-123"],
        ));
    }
    errs
}

/// `maskTrailingDash`, which replaces the last two bytes of a name ending in
/// `-` with `a` (so the name also gets one byte shorter).
fn mask_trailing_dash(name: &[u8]) -> Vec<u8> {
    if name.len() > 1 && name.ends_with(b"-") {
        let mut m = name[..name.len() - 2].to_vec();
        m.push(b'a');
        return m;
    }
    name.to_vec()
}

/// `IsQualifiedName` (`IsLabelKey`).
fn is_qualified_name(value: &[u8]) -> Vec<String> {
    let mut errs = Vec::new();
    let parts: Vec<&[u8]> = value.split(|&c| c == b'/').collect();
    let name = match parts.as_slice() {
        [name] => *name,
        [prefix, name] => {
            if prefix.is_empty() {
                errs.push("prefix part must be non-empty".to_owned());
            } else {
                for m in is_dns1123_subdomain(prefix, max_len_bytes) {
                    errs.push(format!("prefix part {m}"));
                }
            }
            *name
        }
        _ => {
            errs.push(format!(
                "a valid label key {} with an optional DNS subdomain prefix and '/' (e.g. 'example.com/MyName')",
                regex_error(LABEL_KEY_ERR, label_key_fmt(), &["MyName", "my.name", "123-abc"])
            ));
            return errs;
        }
    };
    if name.is_empty() {
        errs.push("name part must be non-empty".to_owned());
    } else if name.len() > 63 {
        errs.push(format!("name part {}", max_len_bytes(63)));
    }
    if !LABEL_KEY_RE.is_match(name) {
        errs.push(format!(
            "name part {}",
            regex_error(
                LABEL_KEY_ERR,
                label_key_fmt(),
                &["MyName", "my.name", "123-abc"]
            )
        ));
    }
    errs
}

/// `IsValidLabelValue` (`IsLabelValue`).
fn is_label_value(value: &[u8]) -> Vec<String> {
    let mut errs = Vec::new();
    if value.len() > 63 {
        errs.push(max_len_bytes(63));
    }
    if !LABEL_VALUE_RE.is_match(value) {
        errs.push(regex_error(
            LABEL_VALUE_ERR,
            &label_value_fmt(),
            &["MyValue", "my_value", "12345"],
        ));
    }
    errs
}

/// Go's `time.Parse("2006-01-02", s)` succeeding.
fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let digits = |r: std::ops::Range<usize>| -> Option<u32> {
        b[r].iter().try_fold(0u32, |acc, c| {
            c.is_ascii_digit().then(|| acc * 10 + u32::from(c - b'0'))
        })
    };
    let (Some(year), Some(month), Some(day)) = (digits(0..4), digits(5..7), digits(8..10)) else {
        return false;
    };
    if !(1..=12).contains(&month) {
        return false;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (1..=days).contains(&day)
}

/// kube-openapi's `strfmt.IsDateTime`: a date, a `T` (any case), a time
/// with an optional fraction and a `Z` or numeric offset. Everything after a
/// second `T` is ignored, as in Kubernetes.
fn is_date_time(s: &str) -> bool {
    if s.len() < 4 {
        return false;
    }
    let lower = s.to_lowercase();
    let parts: Vec<&str> = lower.split('t').collect();
    if parts.len() < 2 || !is_date(parts[0]) {
        return false;
    }
    let Some(m) = TIME_RE.captures(parts[1].as_bytes()) else {
        return false;
    };
    let field = |i: usize| m.get(i).map_or(&b""[..], |x| x.as_bytes());
    field(1) <= &b"23"[..] && field(2) <= &b"59"[..] && field(3) <= &b"59"[..]
}

/// A format of Kubernetes' format library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NamedFormat {
    Dns1123Label,
    Dns1123Subdomain,
    Dns1035Label,
    QualifiedName,
    Dns1123LabelPrefix,
    Dns1123SubdomainPrefix,
    Dns1035LabelPrefix,
    LabelValue,
    Uri,
    Uuid,
    Byte,
    Date,
    DateTime,
}

/// `format.named(name)`: the format, or none for an unknown name.
pub fn named(name: &str) -> Option<NamedFormat> {
    NamedFormat::ALL.into_iter().find(|f| f.cel_name() == name)
}

impl NamedFormat {
    /// Every format, in Kubernetes' order.
    pub const ALL: [NamedFormat; 13] = [
        NamedFormat::Dns1123Label,
        NamedFormat::Dns1123Subdomain,
        NamedFormat::Dns1035Label,
        NamedFormat::QualifiedName,
        NamedFormat::Dns1123LabelPrefix,
        NamedFormat::Dns1123SubdomainPrefix,
        NamedFormat::Dns1035LabelPrefix,
        NamedFormat::LabelValue,
        NamedFormat::Uri,
        NamedFormat::Uuid,
        NamedFormat::Byte,
        NamedFormat::Date,
        NamedFormat::DateTime,
    ];

    /// The name CEL uses: `format.named("<name>")` and `format.<name>()`.
    pub fn cel_name(self) -> &'static str {
        match self {
            NamedFormat::Dns1123Label => "dns1123Label",
            NamedFormat::Dns1123Subdomain => "dns1123Subdomain",
            NamedFormat::Dns1035Label => "dns1035Label",
            NamedFormat::QualifiedName => "qualifiedName",
            NamedFormat::Dns1123LabelPrefix => "dns1123LabelPrefix",
            NamedFormat::Dns1123SubdomainPrefix => "dns1123SubdomainPrefix",
            NamedFormat::Dns1035LabelPrefix => "dns1035LabelPrefix",
            NamedFormat::LabelValue => "labelValue",
            NamedFormat::Uri => "uri",
            NamedFormat::Uuid => "uuid",
            NamedFormat::Byte => "byte",
            NamedFormat::Date => "date",
            NamedFormat::DateTime => "datetime",
        }
    }

    /// Kubernetes' internal name of the format (`Format.Name`).
    pub fn name(self) -> &'static str {
        match self {
            NamedFormat::Dns1123Label => "DNS1123Label",
            NamedFormat::Dns1123Subdomain => "DNS1123Subdomain",
            NamedFormat::Dns1035Label => "DNS1035Label",
            NamedFormat::QualifiedName => "QualifiedName",
            NamedFormat::Dns1123LabelPrefix => "DNS1123LabelPrefix",
            NamedFormat::Dns1123SubdomainPrefix => "DNS1123SubdomainPrefix",
            NamedFormat::Dns1035LabelPrefix => "DNS1035LabelPrefix",
            NamedFormat::LabelValue => "LabelValue",
            NamedFormat::Uri => "URI",
            NamedFormat::Uuid => "uuid",
            NamedFormat::Byte => "byte",
            NamedFormat::Date => "date",
            NamedFormat::DateTime => "datetime",
        }
    }

    /// `validate(string)`: `None` when the string is valid, otherwise
    /// Kubernetes' messages.
    pub fn validate(self, s: &str) -> Option<Vec<String>> {
        let b = s.as_bytes();
        let single = |ok: bool, msg: &str| if ok { Vec::new() } else { vec![msg.to_owned()] };
        let errs = match self {
            NamedFormat::Dns1123Label => is_dns1123_label(b),
            NamedFormat::Dns1123Subdomain => is_dns1123_subdomain(b, max_len_chars),
            NamedFormat::Dns1035Label => is_dns1035_label(b),
            NamedFormat::QualifiedName => is_qualified_name(b),
            NamedFormat::Dns1123LabelPrefix => is_dns1123_label(&mask_trailing_dash(b)),
            NamedFormat::Dns1123SubdomainPrefix => {
                is_dns1123_subdomain(&mask_trailing_dash(b), max_len_chars)
            }
            NamedFormat::Dns1035LabelPrefix => is_dns1035_label(&mask_trailing_dash(b)),
            NamedFormat::LabelValue => is_label_value(b),
            NamedFormat::Uri => match parse_request_uri(s) {
                Ok(_) => Vec::new(),
                Err(e) => vec![e],
            },
            NamedFormat::Uuid => single(UUID_RE.is_match(b), "does not match the UUID format"),
            NamedFormat::Byte => single(BASE64_RE.is_match(b), "invalid base64"),
            NamedFormat::Date => single(is_date(s), "invalid date"),
            NamedFormat::DateTime => single(is_date_time(s), "invalid datetime"),
        };
        (!errs.is_empty()).then_some(errs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(name: &str, s: &str) -> Option<Vec<String>> {
        named(name).unwrap().validate(s)
    }

    #[test]
    fn names() {
        assert_eq!(named("dns1123Label"), Some(NamedFormat::Dns1123Label));
        assert_eq!(named("DNS1123Label"), None);
        assert_eq!(named("datetime").unwrap().name(), "datetime");
        assert_eq!(named("uri").unwrap().name(), "URI");
        for f in NamedFormat::ALL {
            assert_eq!(named(f.cel_name()), Some(f));
        }
    }

    #[test]
    fn dns_names() {
        assert_eq!(v("dns1123Label", "my-name"), None);
        assert_eq!(
            v("dns1123Label", "Abc"),
            Some(vec![
                "a lowercase RFC 1123 label must consist of lower case alphanumeric characters or '-', and must start and end with an alphanumeric character (e.g. 'my-name',  or '123-abc', regex used for validation is '[a-z0-9]([-a-z0-9]*[a-z0-9])?')".to_owned()
            ])
        );
        assert_eq!(
            v("dns1123Label", "a.b"),
            Some(vec!["must not contain dots".to_owned()])
        );
        assert_eq!(
            v("dns1123Label", &"a".repeat(64)),
            Some(vec!["must be no more than 63 characters".to_owned()])
        );
        assert_eq!(v("dns1123Subdomain", "a.b.c"), None);
        assert!(v("dns1123Subdomain", "a..b").is_some());
        assert_eq!(v("dns1035Label", "abc-123"), None);
        assert!(v("dns1035Label", "1abc").is_some());
        // Prefix formats allow a trailing dash.
        assert_eq!(v("dns1123LabelPrefix", "my-name-"), None);
        assert!(v("dns1123Label", "my-name-").is_some());
        assert_eq!(v("dns1035LabelPrefix", "a-"), None);
        assert_eq!(v("dns1123SubdomainPrefix", "a.b-"), None);
    }

    #[test]
    fn label_keys_and_values() {
        assert_eq!(v("qualifiedName", "example.com/MyName"), None);
        assert_eq!(v("qualifiedName", "MyName"), None);
        assert_eq!(
            v("qualifiedName", "/a"),
            Some(vec!["prefix part must be non-empty".to_owned()])
        );
        assert_eq!(
            v("qualifiedName", &"a".repeat(64)),
            Some(vec!["name part must be no more than 63 bytes".to_owned()])
        );
        assert_eq!(v("qualifiedName", "a/b/c").map(|e| e.len()), Some(1));
        assert_eq!(v("labelValue", ""), None);
        assert_eq!(v("labelValue", "my_value"), None);
        assert!(v("labelValue", "-a").is_some());
    }

    #[test]
    fn crd_formats() {
        assert_eq!(v("uri", "https://example.com"), None);
        assert_eq!(
            v("uri", "example.com"),
            Some(vec![
                "parse \"example.com\": invalid URI for request".to_owned()
            ])
        );
        assert_eq!(v("uuid", "123e4567-E89B-12d3-a456-426614174000"), None);
        assert_eq!(v("uuid", "123e4567e89b12d3a456426614174000"), None);
        assert_eq!(
            v("uuid", "123e4567"),
            Some(vec!["does not match the UUID format".to_owned()])
        );
        assert_eq!(v("byte", "aGVsbG8="), None);
        assert_eq!(v("byte", ""), Some(vec!["invalid base64".to_owned()]));
        assert_eq!(v("date", "2024-02-29"), None);
        assert_eq!(
            v("date", "2023-02-29"),
            Some(vec!["invalid date".to_owned()])
        );
        assert!(v("date", "2023-1-01").is_some());
        assert_eq!(v("datetime", "2024-01-01T10:00:00Z"), None);
        assert_eq!(v("datetime", "2024-01-01t10:00:00.123+02:00"), None);
        assert_eq!(
            v("datetime", "2024-01-01T24:00:00Z"),
            Some(vec!["invalid datetime".to_owned()])
        );
        assert!(v("datetime", "2024-01-01 10:00:00Z").is_some());
    }
}
