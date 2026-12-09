//! Kubernetes' URL library: `url(string)`, `isURL(string)` and the methods on
//! the URL type. Kubernetes checks the string with Go's `url.ParseRequestURI`
//! (an absolute URI or an absolute path, no fragment handling) and then keeps
//! the result of `url.Parse`; this module ports both from Go's `net/url`.
//!
//! Equality: Kubernetes compares two URLs by their string forms
//! (`URL.String()`); `PartialEq` here does the same.
//!
//! Go strings may hold any bytes, so a host, path or query that
//! percent-decodes to invalid UTF-8 is returned with replacement characters.

use std::collections::BTreeMap;
use std::fmt;

use super::goquote::{quote, quote_bytes};
use super::net::go_parse_addr;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Path,
    Host,
    Zone,
    UserPassword,
    QueryComponent,
    Fragment,
}

/// Go's `shouldEscape`.
fn should_escape(c: u8, mode: Mode) -> bool {
    if c.is_ascii_alphanumeric() {
        return false;
    }
    if (mode == Mode::Host || mode == Mode::Zone)
        && matches!(
            c,
            b'!' | b'$'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
                | b':'
                | b'['
                | b']'
                | b'<'
                | b'>'
                | b'"'
        )
    {
        return false;
    }
    match c {
        b'-' | b'_' | b'.' | b'~' => return false,
        b'$' | b'&' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'?' | b'@' => match mode {
            Mode::Path => return c == b'?',
            Mode::UserPassword => return matches!(c, b'@' | b'/' | b'?' | b':'),
            Mode::QueryComponent => return true,
            Mode::Fragment => return false,
            Mode::Host | Mode::Zone => {}
        },
        _ => {}
    }
    !(mode == Mode::Fragment && matches!(c, b'!' | b'(' | b')' | b'*'))
}

fn unhex(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    }
}

fn escape_error(s: &[u8]) -> String {
    format!("invalid URL escape {}", quote_bytes(s))
}

/// Go's `unescape`.
fn unescape(s: &[u8], mode: Mode) -> Result<Vec<u8>, String> {
    let mut n = 0;
    let mut has_plus = false;
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'%' => {
                n += 1;
                if i + 2 >= s.len()
                    || !s[i + 1].is_ascii_hexdigit()
                    || !s[i + 2].is_ascii_hexdigit()
                {
                    let rest = &s[i..];
                    return Err(escape_error(&rest[..rest.len().min(3)]));
                }
                if mode == Mode::Host && unhex(s[i + 1]) < 8 && &s[i..i + 3] != b"%25" {
                    return Err(escape_error(&s[i..i + 3]));
                }
                if mode == Mode::Zone {
                    let v = (unhex(s[i + 1]) << 4) | unhex(s[i + 2]);
                    if &s[i..i + 3] != b"%25" && v != b' ' && should_escape(v, Mode::Host) {
                        return Err(escape_error(&s[i..i + 3]));
                    }
                }
                i += 3;
            }
            b'+' => {
                has_plus = mode == Mode::QueryComponent;
                i += 1;
            }
            c => {
                if (mode == Mode::Host || mode == Mode::Zone) && c < 0x80 && should_escape(c, mode)
                {
                    return Err(format!(
                        "invalid character {} in host name",
                        quote_bytes(&s[i..i + 1])
                    ));
                }
                i += 1;
            }
        }
    }
    if n == 0 && !has_plus {
        return Ok(s.to_vec());
    }
    let plus = if mode == Mode::QueryComponent {
        b' '
    } else {
        b'+'
    };
    let mut t = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'%' => {
                t.push((unhex(s[i + 1]) << 4) | unhex(s[i + 2]));
                i += 2;
            }
            b'+' => t.push(plus),
            c => t.push(c),
        }
        i += 1;
    }
    Ok(t)
}

/// Go's `escape`.
fn escape(s: &[u8], mode: Mode) -> String {
    const UPPER_HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut t = String::with_capacity(s.len());
    for &c in s {
        if c == b' ' && mode == Mode::QueryComponent {
            t.push('+');
        } else if should_escape(c, mode) {
            t.push('%');
            t.push(char::from(UPPER_HEX[usize::from(c >> 4)]));
            t.push(char::from(UPPER_HEX[usize::from(c & 15)]));
        } else {
            t.push(char::from(c));
        }
    }
    t
}

/// Go's `validEncoded`.
fn valid_encoded(s: &str, mode: Mode) -> bool {
    s.bytes().all(|c| {
        matches!(
            c,
            b'!' | b'$'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
                | b':'
                | b'@'
                | b'['
                | b']'
                | b'%'
        ) || !should_escape(c, mode)
    })
}

fn valid_optional_port(port: &[u8]) -> bool {
    if port.is_empty() {
        return true;
    }
    port[0] == b':' && port[1..].iter().all(u8::is_ascii_digit)
}

fn valid_userinfo(s: &str) -> bool {
    s.chars().all(|r| {
        r.is_ascii_alphanumeric()
            || matches!(
                r,
                '-' | '.'
                    | '_'
                    | ':'
                    | '~'
                    | '!'
                    | '$'
                    | '&'
                    | '\''
                    | '('
                    | ')'
                    | '*'
                    | '+'
                    | ','
                    | ';'
                    | '='
                    | '%'
                    | '@'
            )
    })
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[derive(Clone, Debug)]
struct Userinfo {
    username: Vec<u8>,
    password: Option<Vec<u8>>,
}

impl Userinfo {
    fn to_go_string(&self) -> String {
        let mut s = escape(&self.username, Mode::UserPassword);
        if let Some(p) = &self.password {
            s.push(':');
            s.push_str(&escape(p, Mode::UserPassword));
        }
        s
    }
}

/// A URL as Go's `url.URL` holds it.
#[derive(Clone, Debug, Default)]
pub struct Url {
    scheme: String,
    opaque: String,
    user: Option<Userinfo>,
    host: Vec<u8>,
    path: Vec<u8>,
    raw_path: String,
    omit_host: bool,
    force_query: bool,
    raw_query: String,
    fragment: Vec<u8>,
    raw_fragment: String,
}

/// `isURL(string)`: whether Go's `url.ParseRequestURI` accepts the string.
pub fn is_url(s: &str) -> bool {
    parse_request_uri(s).is_ok()
}

/// Go's `url.ParseRequestURI`, with Go's error text (`parse "x": ...`).
pub fn parse_request_uri(raw: &str) -> Result<Url, String> {
    parse(raw, true).map_err(|e| format!("parse {}: {e}", quote(raw)))
}

/// Go's `url.Parse`, with Go's error text.
pub fn go_parse(raw: &str) -> Result<Url, String> {
    let (u, frag) = match raw.find('#') {
        Some(i) => (&raw[..i], &raw[i + 1..]),
        None => (raw, ""),
    };
    let mut url = parse(u, false).map_err(|e| format!("parse {}: {e}", quote(u)))?;
    if frag.is_empty() {
        return Ok(url);
    }
    url.set_fragment(frag)
        .map_err(|e| format!("parse {}: {e}", quote(raw)))?;
    Ok(url)
}

fn get_scheme(raw: &str) -> Result<(&str, &str), String> {
    for (i, c) in raw.bytes().enumerate() {
        match c {
            b'a'..=b'z' | b'A'..=b'Z' => {}
            b'0'..=b'9' | b'+' | b'-' | b'.' => {
                if i == 0 {
                    return Ok(("", raw));
                }
            }
            b':' => {
                if i == 0 {
                    return Err("missing protocol scheme".to_owned());
                }
                return Ok((&raw[..i], &raw[i + 1..]));
            }
            _ => return Ok(("", raw)),
        }
    }
    Ok(("", raw))
}

/// Go's `parse`.
fn parse(raw: &str, via_request: bool) -> Result<Url, String> {
    if raw.bytes().any(|b| b < b' ' || b == 0x7f) {
        return Err("net/url: invalid control character in URL".to_owned());
    }
    if raw.is_empty() && via_request {
        return Err("empty url".to_owned());
    }
    let mut url = Url::default();
    if raw == "*" {
        url.path = b"*".to_vec();
        return Ok(url);
    }
    let (scheme, mut rest) = get_scheme(raw)?;
    url.scheme = scheme.to_ascii_lowercase();

    if rest.ends_with('?') && rest.matches('?').count() == 1 {
        url.force_query = true;
        rest = &rest[..rest.len() - 1];
    } else if let Some(i) = rest.find('?') {
        url.raw_query = rest[i + 1..].to_owned();
        rest = &rest[..i];
    }

    if !rest.starts_with('/') {
        if !url.scheme.is_empty() {
            url.opaque = rest.to_owned();
            return Ok(url);
        }
        if via_request {
            return Err("invalid URI for request".to_owned());
        }
        let segment = rest.split('/').next().unwrap_or("");
        if segment.contains(':') {
            return Err("first path segment in URL cannot contain colon".to_owned());
        }
    }

    if (!url.scheme.is_empty() || !via_request && !rest.starts_with("///"))
        && rest.starts_with("//")
    {
        let mut authority = &rest[2..];
        rest = "";
        if let Some(i) = authority.find('/') {
            rest = &authority[i..];
            authority = &authority[..i];
        }
        let (user, host) = parse_authority(&url.scheme, authority)?;
        url.user = user;
        url.host = host;
    } else if !url.scheme.is_empty() && rest.starts_with('/') {
        url.omit_host = true;
    }
    url.set_path(rest)?;
    Ok(url)
}

fn parse_authority(scheme: &str, authority: &str) -> Result<(Option<Userinfo>, Vec<u8>), String> {
    let at = authority.rfind('@');
    let host = match at {
        None => parse_host(scheme, authority)?,
        Some(i) => parse_host(scheme, &authority[i + 1..])?,
    };
    let Some(i) = at else {
        return Ok((None, host));
    };
    let userinfo = &authority[..i];
    if !valid_userinfo(userinfo) {
        return Err("net/url: invalid userinfo".to_owned());
    }
    let user = match userinfo.find(':') {
        None => Userinfo {
            username: unescape(userinfo.as_bytes(), Mode::UserPassword)?,
            password: None,
        },
        Some(c) => Userinfo {
            username: unescape(&userinfo.as_bytes()[..c], Mode::UserPassword)?,
            password: Some(unescape(&userinfo.as_bytes()[c + 1..], Mode::UserPassword)?),
        },
    };
    Ok((Some(user), host))
}

/// Go's `parseHost`, with the strict handling of extra colons in `http` and
/// `https` hosts that is Go's default.
fn parse_host(scheme: &str, host: &str) -> Result<Vec<u8>, String> {
    let open = host.rfind('[');
    if matches!(open, Some(i) if i > 0) {
        return Err("invalid IP-literal".to_owned());
    }
    if open == Some(0) {
        let Some(close) = host.rfind(']') else {
            return Err("missing ']' in host".to_owned());
        };
        let colon_port = &host[close + 1..];
        if !valid_optional_port(colon_port.as_bytes()) {
            return Err(format!("invalid port {} after host", quote(colon_port)));
        }
        let unescaped_colon_port = unescape(colon_port.as_bytes(), Mode::Host)?;
        let hostname = host.get(1..close).unwrap_or("");
        let unescaped_hostname = match hostname.find("%25") {
            Some(z) => {
                let mut h = unescape(&hostname.as_bytes()[..z], Mode::Host)?;
                h.extend(unescape(&hostname.as_bytes()[z..], Mode::Zone)?);
                h
            }
            None => unescape(hostname.as_bytes(), Mode::Host)?,
        };
        let parsed =
            go_parse_addr(&unescaped_hostname).map_err(|e| format!("invalid host: {e}"))?;
        if parsed.addr.is_ipv4() {
            return Err("invalid IP-literal".to_owned());
        }
        let mut out = b"[".to_vec();
        out.extend(unescaped_hostname);
        out.push(b']');
        out.extend(unescaped_colon_port);
        return Ok(out);
    }
    if let Some(first) = host.find(':') {
        let last = host.rfind(':').unwrap_or(first);
        let i = if last != first && scheme != "http" && scheme != "https" {
            last
        } else {
            first
        };
        let colon_port = &host[i..];
        if !valid_optional_port(colon_port.as_bytes()) {
            return Err(format!("invalid port {} after host", quote(colon_port)));
        }
    }
    unescape(host.as_bytes(), Mode::Host)
}

/// Go's `splitHostPort`.
fn split_host_port(host_port: &[u8]) -> (&[u8], &[u8]) {
    let mut host = host_port;
    let mut port: &[u8] = b"";
    if let Some(colon) = host.iter().rposition(|&c| c == b':')
        && valid_optional_port(&host[colon..])
    {
        port = &host[colon + 1..];
        host = &host[..colon];
    }
    if host.len() >= 2 && host.starts_with(b"[") && host.ends_with(b"]") {
        host = &host[1..host.len() - 1];
    }
    (host, port)
}

impl Url {
    /// `url(string)`: Kubernetes' checks and error text.
    pub fn parse(s: &str) -> Result<Url, String> {
        parse_request_uri(s)
            .and_then(|_| go_parse(s))
            .map_err(|e| format!("URL parse error during conversion from string: {e}"))
    }

    fn set_path(&mut self, p: &str) -> Result<(), String> {
        let path = unescape(p.as_bytes(), Mode::Path)?;
        self.raw_path = if escape(&path, Mode::Path) == p {
            String::new()
        } else {
            p.to_owned()
        };
        self.path = path;
        Ok(())
    }

    fn set_fragment(&mut self, f: &str) -> Result<(), String> {
        let frag = unescape(f.as_bytes(), Mode::Fragment)?;
        self.raw_fragment = if escape(&frag, Mode::Fragment) == f {
            String::new()
        } else {
            f.to_owned()
        };
        self.fragment = frag;
        Ok(())
    }

    fn escaped_fragment(&self) -> String {
        if !self.raw_fragment.is_empty()
            && valid_encoded(&self.raw_fragment, Mode::Fragment)
            && unescape(self.raw_fragment.as_bytes(), Mode::Fragment)
                .is_ok_and(|f| f == self.fragment)
        {
            return self.raw_fragment.clone();
        }
        escape(&self.fragment, Mode::Fragment)
    }

    /// `getScheme()`: lower case, empty for a path.
    pub fn get_scheme(&self) -> String {
        self.scheme.clone()
    }

    /// `getHost()`: host and port, with brackets around an IPv6 address.
    pub fn get_host(&self) -> String {
        lossy(&self.host)
    }

    /// `getHostname()`: the host without port or brackets.
    pub fn get_hostname(&self) -> String {
        lossy(split_host_port(&self.host).0)
    }

    /// `getPort()`: the port, or an empty string.
    pub fn get_port(&self) -> String {
        lossy(split_host_port(&self.host).1)
    }

    /// `getEscapedPath()`: Go's `URL.EscapedPath()`.
    pub fn get_escaped_path(&self) -> String {
        if !self.raw_path.is_empty()
            && valid_encoded(&self.raw_path, Mode::Path)
            && unescape(self.raw_path.as_bytes(), Mode::Path).is_ok_and(|p| p == self.path)
        {
            return self.raw_path.clone();
        }
        if self.path == b"*" {
            return "*".to_owned();
        }
        escape(&self.path, Mode::Path)
    }

    /// `getQuery()`: Go's `URL.Query()`, which skips pairs it cannot decode
    /// and pairs holding `;`, and returns nothing for more than 10000 pairs.
    pub fn get_query(&self) -> BTreeMap<String, Vec<String>> {
        let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let query = self.raw_query.as_str();
        if query.matches('&').count() + 1 > 10000 {
            return m;
        }
        for pair in query.split('&') {
            if pair.contains(';') || pair.is_empty() {
                continue;
            }
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let Ok(key) = unescape(key.as_bytes(), Mode::QueryComponent) else {
                continue;
            };
            let Ok(value) = unescape(value.as_bytes(), Mode::QueryComponent) else {
                continue;
            };
            m.entry(lossy(&key)).or_default().push(lossy(&value));
        }
        m
    }

    /// Go's `URL.String()`.
    pub fn to_go_string(&self) -> String {
        let mut buf = String::new();
        if !self.scheme.is_empty() {
            buf.push_str(&self.scheme);
            buf.push(':');
        }
        if !self.opaque.is_empty() {
            buf.push_str(&self.opaque);
        } else {
            if (!self.scheme.is_empty() || !self.host.is_empty() || self.user.is_some())
                && !(self.omit_host && self.host.is_empty() && self.user.is_none())
            {
                if !self.host.is_empty() || !self.path.is_empty() || self.user.is_some() {
                    buf.push_str("//");
                }
                if let Some(u) = &self.user {
                    buf.push_str(&u.to_go_string());
                    buf.push('@');
                }
                if !self.host.is_empty() {
                    buf.push_str(&escape(&self.host, Mode::Host));
                }
            }
            let mut path = self.get_escaped_path();
            if self.omit_host
                && self.host.is_empty()
                && self.user.is_none()
                && path.starts_with("//")
            {
                buf.push_str("%2F");
                path.remove(0);
            }
            if !path.is_empty() && !path.starts_with('/') && !self.host.is_empty() {
                buf.push('/');
            }
            if buf.is_empty() && path.split('/').next().unwrap_or("").contains(':') {
                buf.push_str("./");
            }
            buf.push_str(&path);
        }
        if self.force_query || !self.raw_query.is_empty() {
            buf.push('?');
            buf.push_str(&self.raw_query);
        }
        if !self.fragment.is_empty() {
            buf.push('#');
            buf.push_str(&self.escaped_fragment());
        }
        buf
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_go_string())
    }
}

impl PartialEq for Url {
    fn eq(&self, other: &Self) -> bool {
        self.to_go_string() == other.to_go_string()
    }
}

impl Eq for Url {}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn accessors() {
        let x = u("HTTPS://user:pw@Example.com:8080/a%20b/c?x=1&x=2&y=a+b#frag");
        assert_eq!(x.get_scheme(), "https");
        assert_eq!(x.get_host(), "Example.com:8080");
        assert_eq!(x.get_hostname(), "Example.com");
        assert_eq!(x.get_port(), "8080");
        assert_eq!(x.get_escaped_path(), "/a%20b/c");
        let q = x.get_query();
        assert_eq!(q["x"], vec!["1", "2"]);
        assert_eq!(q["y"], vec!["a b"]);
        assert_eq!(
            x.to_string(),
            "https://user:pw@Example.com:8080/a%20b/c?x=1&x=2&y=a+b#frag"
        );
        let v6 = u("https://[::1]:80/");
        assert_eq!(v6.get_host(), "[::1]:80");
        assert_eq!(v6.get_hostname(), "::1");
        assert_eq!(v6.get_port(), "80");
        let path = u("/absolute/path");
        assert_eq!(path.get_scheme(), "");
        assert_eq!(path.get_host(), "");
        assert_eq!(path.get_escaped_path(), "/absolute/path");
    }

    #[test]
    fn rejects_what_parse_request_uri_rejects() {
        assert!(!is_url("example.com"));
        assert!(!is_url("relative/path"));
        assert!(!is_url(""));
        assert!(is_url("mailto:someone@example.com"));
        assert!(is_url("https://example.com/#frag"));
        assert_eq!(
            Url::parse("example.com").unwrap_err(),
            "URL parse error during conversion from string: parse \"example.com\": invalid URI for request"
        );
        assert_eq!(
            Url::parse("https://a b.com").unwrap_err(),
            "URL parse error during conversion from string: parse \"https://a b.com\": invalid character \" \" in host name"
        );
        assert_eq!(
            Url::parse("http://a:b:c/").unwrap_err(),
            "URL parse error during conversion from string: parse \"http://a:b:c/\": invalid port \":b:c\" after host"
        );
        assert_eq!(
            Url::parse("/a%zz").unwrap_err(),
            "URL parse error during conversion from string: parse \"/a%zz\": invalid URL escape \"%zz\""
        );
        assert_eq!(
            parse_request_uri(":x").unwrap_err(),
            "parse \":x\": missing protocol scheme"
        );
    }

    #[test]
    fn fragments_are_split_off_by_parse() {
        let x = u("https://example.com/p?q=1#a b");
        assert_eq!(x.get_escaped_path(), "/p");
        assert_eq!(x.to_string(), "https://example.com/p?q=1#a%20b");
    }

    #[test]
    fn equality_uses_the_string_form() {
        assert_eq!(u("HTTPS://example.com"), u("https://example.com"));
        assert_ne!(u("https://example.com"), u("https://example.com/"));
    }
}
