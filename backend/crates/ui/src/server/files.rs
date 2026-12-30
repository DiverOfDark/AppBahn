//! The built web app: its assets for anyone, its pages for people signed in.

use std::path::Path as FsPath;

use axum::extract::State;
use axum::http::header::{ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_ENCODING, CONTENT_TYPE, VARY};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

use super::{Shared, redirect, require};

/// The built app: its assets for anyone, its pages for people signed in.
pub(super) async fn files(State(app): Shared, headers: HeaderMap, uri: Uri) -> Response {
    let path = uri.path();
    if path.starts_with("/api/") || path.starts_with("/auth/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    if path == "/index.html" {
        return redirect("/");
    }
    let Some(relative) = safe_path(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let is_file = relative
        .rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.'));
    if is_file {
        return serve(&relative, path.starts_with("/assets/"), &headers);
    }
    if path != "/signed-out" {
        let return_to = uri.path_and_query().map_or("/", |p| p.as_str());
        if let Err(r) = require(&app, &headers, return_to).await {
            return r;
        }
    }
    page(&app.config.scripts, &headers)
}

/// The app's page. With scripts configured, the built page with a tag for
/// each at the end of its head, as it is; without, the built page in the
/// smallest coding the request takes.
fn page(scripts: &[String], headers: &HeaderMap) -> Response {
    if scripts.is_empty() {
        return serve("index.html", false, headers);
    }
    let Some(built) = web_file("index.html") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (
                CONTENT_TYPE,
                HeaderValue::from_static(content_type("index.html")),
            ),
            (CACHE_CONTROL, HeaderValue::from_static("no-cache")),
        ],
        with_scripts(built, scripts),
    )
        .into_response()
}

/// The page with a classic `<script>` for each address, in order, at the
/// end of its head: each runs as the parser reaches it, before the app's
/// module, which runs once the page is parsed. The addresses are checked
/// when the settings are read (`config::script`).
fn with_scripts(page: &[u8], scripts: &[String]) -> Vec<u8> {
    let text = String::from_utf8_lossy(page);
    let tags: String = scripts
        .iter()
        .map(|s| format!("<script src=\"{s}\"></script>"))
        .collect();
    match text.rfind("</head>") {
        Some(at) => format!("{}{tags}{}", &text[..at], &text[at..]),
        None => format!("{tags}{text}"),
    }
    .into_bytes()
}

/// The built web app, embedded when the binary was built: each file's path
/// in the app, with `/` between its parts, and its bytes, sorted by path.
static WEB: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/web.rs"));

/// A file of the built web app, by its path in the app.
fn web_file(name: &str) -> Option<&'static [u8]> {
    WEB.binary_search_by(|(n, _)| (*n).cmp(name))
        .ok()
        .map(|i| WEB[i].1)
}

/// Whether the binary was built with the web app.
pub fn has_web_app() -> bool {
    web_file("index.html").is_some()
}

/// The request path as a path in the app, or `None` when it would leave it.
fn safe_path(path: &str) -> Option<String> {
    let decoded = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()?;
    let mut parts = Vec::new();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

fn serve(name: &str, immutable: bool, headers: &HeaderMap) -> Response {
    let Some(file) = pick(name, headers, web_file) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let cache = if immutable {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let mut response = (
        [
            (CONTENT_TYPE, HeaderValue::from_static(content_type(name))),
            (CACHE_CONTROL, HeaderValue::from_static(cache)),
        ],
        file.body,
    )
        .into_response();
    let sent = response.headers_mut();
    if let Some(coding) = file.coding {
        sent.insert(CONTENT_ENCODING, HeaderValue::from_static(coding));
    }
    if file.compressed {
        sent.insert(VARY, HeaderValue::from_static("accept-encoding"));
    }
    response
}

/// The content codings the build compresses files in, the smallest first,
/// with the suffix of each one's file beside the original.
const CODINGS: [(&str, &str); 2] = [("br", ".br"), ("gzip", ".gz")];

/// A file to send: its bytes, the coding they are in, and whether the file
/// comes compressed at all, so that what is sent depends on
/// `Accept-Encoding`.
#[derive(Debug, PartialEq)]
struct Picked {
    body: &'static [u8],
    coding: Option<&'static str>,
    compressed: bool,
}

/// The file `name` in the smallest coding the request takes, of those the
/// build compressed it in, or as it is.
fn pick(
    name: &str,
    headers: &HeaderMap,
    file: impl Fn(&str) -> Option<&'static [u8]>,
) -> Option<Picked> {
    let identity = file(name)?;
    let variants: Vec<_> = CODINGS
        .iter()
        .filter_map(|(coding, suffix)| Some((*coding, file(&format!("{name}{suffix}"))?)))
        .collect();
    let chosen = variants.iter().find(|(coding, _)| accepts(headers, coding));
    Some(Picked {
        body: chosen.map_or(identity, |(_, body)| body),
        coding: chosen.map(|(coding, _)| *coding),
        compressed: !variants.is_empty(),
    })
}

/// Whether a request's `Accept-Encoding` takes `coding`: names it, or
/// `*` and not `coding`, without `q=0`.
fn accepts(headers: &HeaderMap, coding: &str) -> bool {
    let mut any = false;
    let items = headers
        .get_all(ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','));
    for item in items {
        let mut parts = item.split(';').map(str::trim);
        let name = parts.next().unwrap_or_default();
        let refused = parts.any(|p| {
            p.split_once('=').is_some_and(|(k, q)| {
                k.trim().eq_ignore_ascii_case("q")
                    && q.trim().parse::<f32>().is_ok_and(|q| q == 0.0)
            })
        });
        if name.eq_ignore_ascii_case(coding) {
            return !refused;
        }
        if name == "*" {
            any = !refused;
        }
    }
    any
}

fn content_type(file: &str) -> &'static str {
    match FsPath::new(file)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_app() {
        assert_eq!(
            safe_path("/assets/app.js").as_deref(),
            Some("assets/app.js")
        );
        assert_eq!(safe_path("/").as_deref(), Some(""));
        assert_eq!(safe_path("/../etc/passwd"), None);
        assert_eq!(safe_path("/assets/%2e%2e/%2e%2e/etc/passwd"), None);
        assert_eq!(safe_path("/assets/./x.js").as_deref(), Some("assets/x.js"));
    }

    #[test]
    fn configured_scripts_end_the_page_s_head_in_order() {
        let built = b"<html><head><title>AppBahn</title><script type=\"module\" src=\"/assets/app.js\"></script></head><body></body></html>";
        let changed = String::from_utf8(with_scripts(
            built,
            &["/tools/a.js".into(), "https://cdn.example.com/b.js".into()],
        ))
        .expect("text");
        assert_eq!(
            changed,
            "<html><head><title>AppBahn</title><script type=\"module\" src=\"/assets/app.js\"></script>\
             <script src=\"/tools/a.js\"></script><script src=\"https://cdn.example.com/b.js\"></script>\
             </head><body></body></html>"
        );
        if has_web_app() {
            // The changed page goes as it is: its compressed copies are the
            // built page's.
            let sent = page(&["/tools/a.js".into()], &accepting("gzip, br"));
            assert!(sent.headers().get(CONTENT_ENCODING).is_none());
        }
    }

    #[test]
    fn the_web_app_is_sorted_for_lookups() {
        assert!(WEB.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn files_get_their_content_type() {
        assert_eq!(content_type("a/b.woff2"), "font/woff2");
        assert_eq!(content_type("index.html"), "text/html; charset=utf-8");
        assert_eq!(content_type("x"), "application/octet-stream");
    }

    fn accepting(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT_ENCODING,
            HeaderValue::from_str(value).expect("a header"),
        );
        headers
    }

    #[test]
    fn a_request_takes_the_codings_it_names() {
        let takes = |value: &str| {
            let headers = accepting(value);
            CODINGS.map(|(coding, _)| accepts(&headers, coding))
        };
        assert_eq!(takes("gzip, deflate, br, zstd"), [true, true]);
        assert_eq!(takes("gzip"), [false, true]);
        assert_eq!(takes("BR;q=0.5"), [true, false]);
        assert_eq!(takes("br;q=0, gzip;q=1.0"), [false, true]);
        assert_eq!(takes("*"), [true, true]);
        assert_eq!(takes("*;q=0, gzip"), [false, true]);
        assert_eq!(takes("br, *; q=0"), [true, false]);
        assert_eq!(takes("identity"), [false, false]);
        assert_eq!(
            CODINGS.map(|(c, _)| accepts(&HeaderMap::new(), c)),
            [false, false]
        );
    }

    #[test]
    fn a_file_goes_in_the_smallest_coding_the_request_takes() {
        let files = |name: &str| -> Option<&'static [u8]> {
            match name {
                "app.js" => Some(b"plain"),
                "app.js.br" => Some(b"brotli"),
                "app.js.gz" => Some(b"gzip"),
                "logo.png" => Some(b"png"),
                _ => None,
            }
        };
        let picked = |name, value| pick(name, &accepting(value), files);
        let sent = |body, coding, compressed| {
            Some(Picked {
                body,
                coding,
                compressed,
            })
        };
        assert_eq!(
            picked("app.js", "gzip, br"),
            sent(b"brotli", Some("br"), true)
        );
        assert_eq!(picked("app.js", "gzip"), sent(b"gzip", Some("gzip"), true));
        assert_eq!(picked("app.js", "identity"), sent(b"plain", None, true));
        assert_eq!(picked("logo.png", "gzip, br"), sent(b"png", None, false));
        assert_eq!(picked("gone.js", "br"), None);
    }
}
