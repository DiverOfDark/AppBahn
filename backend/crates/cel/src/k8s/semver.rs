//! Kubernetes' semver library: `semver(string)`, `semver(string, bool)`,
//! `isSemver(string)`, `isSemver(string, bool)` and the methods on the semver
//! type, following `github.com/blang/semver/v4` which Kubernetes uses.
//!
//! Equality: Kubernetes' `==` on two versions compares precedence, so build
//! metadata is ignored (`semver("1.0.0+a") == semver("1.0.0+b")`).
//! `PartialEq`, `Eq` and `Ord` here do the same.

use std::cmp::Ordering;
use std::fmt;

use super::goquote::quote;

const NUMBERS: &str = "0123456789";

fn is_alphanum(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-'
}

fn contains_only_numbers(s: &str) -> bool {
    s.chars().all(|c| NUMBERS.contains(c))
}

fn contains_only_alphanum(s: &str) -> bool {
    s.chars().all(is_alphanum)
}

fn has_leading_zeroes(s: &str) -> bool {
    s.len() > 1 && s.as_bytes()[0] == b'0'
}

/// `strconv.ParseUint(s, 10, 64)` for strings of decimal digits.
fn parse_u64(s: &str) -> Result<u64, String> {
    if s.is_empty() {
        return Err(format!(
            "strconv.ParseUint: parsing {}: invalid syntax",
            quote(s)
        ));
    }
    s.parse::<u64>().map_err(|_| {
        format!(
            "strconv.ParseUint: parsing {}: value out of range",
            quote(s)
        )
    })
}

/// One dot-separated part of a pre-release. Numbers sort before words, and
/// words byte-wise.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PreRelease {
    Numeric(u64),
    Alphanumeric(String),
}

impl PreRelease {
    fn parse(s: &str) -> Result<PreRelease, String> {
        if s.is_empty() {
            return Err("Prerelease is empty".to_owned());
        }
        if contains_only_numbers(s) {
            if has_leading_zeroes(s) {
                return Err(format!(
                    "Numeric PreRelease version must not contain leading zeroes {}",
                    quote(s)
                ));
            }
            Ok(PreRelease::Numeric(parse_u64(s)?))
        } else if contains_only_alphanum(s) {
            Ok(PreRelease::Alphanumeric(s.to_owned()))
        } else {
            Err(format!(
                "Invalid character(s) found in prerelease {}",
                quote(s)
            ))
        }
    }
}

impl fmt::Display for PreRelease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PreRelease::Numeric(n) => write!(f, "{n}"),
            PreRelease::Alphanumeric(s) => f.write_str(s),
        }
    }
}

/// A semantic version.
#[derive(Clone, Debug)]
pub struct Semver {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<PreRelease>,
    build: Vec<String>,
}

/// `isSemver(string)`: whether the string parses strictly.
pub fn is_semver(s: &str) -> bool {
    Semver::parse(s).is_ok()
}

/// `isSemver(string, normalize)`.
pub fn is_semver_normalized(s: &str, normalize: bool) -> bool {
    Semver::parse_with(s, normalize).is_ok()
}

impl Semver {
    /// `semver(string)`: blang/semver's strict `Parse`.
    pub fn parse(s: &str) -> Result<Semver, String> {
        if s.is_empty() {
            return Err("Version string empty".to_owned());
        }
        let parts: Vec<&str> = s.splitn(3, '.').collect();
        if parts.len() != 3 {
            return Err("No Major.Minor.Patch elements found".to_owned());
        }
        let major = Self::parse_core(parts[0], "major")?;
        let minor = Self::parse_core(parts[1], "minor")?;

        let mut patch_str = parts[2];
        let mut build: Vec<&str> = Vec::new();
        let mut prerelease: Vec<&str> = Vec::new();
        if let Some(i) = patch_str.find('+') {
            build = patch_str[i + 1..].split('.').collect();
            patch_str = &patch_str[..i];
        }
        if let Some(i) = patch_str.find('-') {
            prerelease = patch_str[i + 1..].split('.').collect();
            patch_str = &patch_str[..i];
        }
        if !contains_only_numbers(patch_str) {
            return Err(format!(
                "Invalid character(s) found in patch number {}",
                quote(patch_str)
            ));
        }
        if has_leading_zeroes(patch_str) {
            return Err(format!(
                "Patch number must not contain leading zeroes {}",
                quote(patch_str)
            ));
        }
        let patch = parse_u64(patch_str)?;

        let pre = prerelease
            .into_iter()
            .map(PreRelease::parse)
            .collect::<Result<Vec<_>, _>>()?;
        let mut builds = Vec::with_capacity(build.len());
        for b in build {
            if b.is_empty() {
                return Err("Build meta data is empty".to_owned());
            }
            if !contains_only_alphanum(b) {
                return Err(format!(
                    "Invalid character(s) found in build meta data {}",
                    quote(b)
                ));
            }
            builds.push(b.to_owned());
        }
        Ok(Semver {
            major,
            minor,
            patch,
            pre,
            build: builds,
        })
    }

    fn parse_core(part: &str, name: &str) -> Result<u64, String> {
        if !contains_only_numbers(part) {
            return Err(format!(
                "Invalid character(s) found in {name} number {}",
                quote(part)
            ));
        }
        if has_leading_zeroes(part) {
            let cap = if name == "major" { "Major" } else { "Minor" };
            return Err(format!(
                "{cap} number must not contain leading zeroes {}",
                quote(part)
            ));
        }
        parse_u64(part)
    }

    /// `semver(string, normalize)`: with `normalize` set, Kubernetes first
    /// drops a leading `v`, strips leading zeros from each of the first three
    /// dot-separated parts and pads `1` or `1.2` with `.0`.
    pub fn parse_with(s: &str, normalize: bool) -> Result<Semver, String> {
        if !normalize {
            return Semver::parse(s);
        }
        let s = s.strip_prefix('v').unwrap_or(s);
        let mut parts: Vec<String> = s.splitn(3, '.').map(str::to_owned).collect();
        for p in &mut parts {
            if p.len() > 1 {
                let mut t = p.trim_start_matches('0').to_owned();
                if t.is_empty() || !t.as_bytes()[0].is_ascii_digit() {
                    t.insert(0, '0');
                }
                *p = t;
            }
        }
        if parts.len() < 3 {
            if parts[parts.len() - 1].contains(['+', '-']) {
                return Err("short version cannot contain PreRelease/Build meta data".to_owned());
            }
            while parts.len() < 3 {
                parts.push("0".to_owned());
            }
        }
        Semver::parse(&parts.join("."))
    }

    /// `major()`. Kubernetes converts the unsigned number to a CEL int, so
    /// values above `i64::MAX` wrap.
    pub fn major(&self) -> i64 {
        self.major as i64
    }

    /// `minor()`, wrapping like `major()`.
    pub fn minor(&self) -> i64 {
        self.minor as i64
    }

    /// `patch()`, wrapping like `major()`.
    pub fn patch(&self) -> i64 {
        self.patch as i64
    }
}

impl Ord for Semver {
    fn cmp(&self, o: &Self) -> Ordering {
        // A version without a pre-release sorts after one with.
        (self.major, self.minor, self.patch, self.pre.is_empty())
            .cmp(&(o.major, o.minor, o.patch, o.pre.is_empty()))
            .then_with(|| self.pre.cmp(&o.pre))
    }
}

impl PartialOrd for Semver {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Semver {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Semver {}

impl fmt::Display for Semver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        for (i, p) in self.pre.iter().enumerate() {
            f.write_str(if i == 0 { "-" } else { "." })?;
            write!(f, "{p}")?;
        }
        for (i, b) in self.build.iter().enumerate() {
            f.write_str(if i == 0 { "+" } else { "." })?;
            f.write_str(b)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Semver {
        Semver::parse(s).unwrap()
    }

    #[test]
    fn parses_strictly() {
        let x = v("1.2.3-alpha.1+build.5");
        assert_eq!((x.major(), x.minor(), x.patch()), (1, 2, 3));
        assert_eq!(x.to_string(), "1.2.3-alpha.1+build.5");
        assert!(is_semver("0.0.0"));
        assert!(!is_semver("v1.2.3"));
        assert!(!is_semver("1.2"));
        assert_eq!(
            Semver::parse("1.2").unwrap_err(),
            "No Major.Minor.Patch elements found"
        );
        assert_eq!(Semver::parse("").unwrap_err(), "Version string empty");
        assert_eq!(
            Semver::parse("01.2.3").unwrap_err(),
            "Major number must not contain leading zeroes \"01\""
        );
        assert_eq!(
            Semver::parse("1.x.3").unwrap_err(),
            "Invalid character(s) found in minor number \"x\""
        );
        assert_eq!(
            Semver::parse("1.2.3-01").unwrap_err(),
            "Numeric PreRelease version must not contain leading zeroes \"01\""
        );
        assert_eq!(Semver::parse("1.2.3-").unwrap_err(), "Prerelease is empty");
        assert_eq!(
            Semver::parse("1.2.3+").unwrap_err(),
            "Build meta data is empty"
        );
        assert_eq!(
            Semver::parse("1..3").unwrap_err(),
            "strconv.ParseUint: parsing \"\": invalid syntax"
        );
        assert_eq!(
            Semver::parse("99999999999999999999.0.0").unwrap_err(),
            "strconv.ParseUint: parsing \"99999999999999999999\": value out of range"
        );
        // Build metadata may have leading zeros.
        assert!(is_semver("1.0.0+001"));
    }

    #[test]
    fn normalizes() {
        assert_eq!(
            Semver::parse_with("v1.2", true).unwrap().to_string(),
            "1.2.0"
        );
        assert_eq!(
            Semver::parse_with("01.02.03", true).unwrap().to_string(),
            "1.2.3"
        );
        assert_eq!(Semver::parse_with("v1", true).unwrap().to_string(), "1.0.0");
        assert_eq!(
            Semver::parse_with("1.2-alpha", true).unwrap_err(),
            "short version cannot contain PreRelease/Build meta data"
        );
        assert!(is_semver_normalized("v1.0.0", true));
        assert!(!is_semver_normalized("v1.0.0", false));
    }

    #[test]
    fn precedence() {
        let order = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "2.0.0",
        ];
        for pair in order.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{pair:?}");
        }
        assert_eq!(v("1.0.0+a"), v("1.0.0+b"));
        assert_eq!(v("1.0.0+a").cmp(&v("1.0.0")), Ordering::Equal);
        // Alphanumeric identifiers compare byte-wise: upper case sorts first.
        assert!(v("1.0.0-Z") < v("1.0.0-a"));
    }

    #[test]
    fn large_numbers_wrap_like_kubernetes() {
        assert_eq!(v("18446744073709551615.0.0").major(), -1);
    }
}
