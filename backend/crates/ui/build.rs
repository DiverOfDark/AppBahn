//! Embeds the built web app in the binary, so `appbahn ui` needs no files
//! beside it.
//!
//! The app comes from `APPBAHN_UI_WEB`, a directory with an `index.html`,
//! when it is set; the build fails when that directory has none. Otherwise it
//! comes from the repository's `frontend/dist` when that has been built, and
//! without either the binary carries no web app and `appbahn ui` refuses to
//! start. After building `frontend/dist` for the first time, rebuild with
//! `cargo clean -p appbahn-ui`: Cargo watches the directory only once it
//! exists.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const VAR: &str = "APPBAHN_UI_WEB";

fn main() -> Result<(), String> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed={VAR}");
    let manifest = PathBuf::from(env("CARGO_MANIFEST_DIR")?);
    let dir = match std::env::var_os(VAR).filter(|v| !v.is_empty()) {
        Some(dir) => {
            let dir = manifest.join(dir);
            if !dir.join("index.html").is_file() {
                return Err(format!("{VAR}: {} has no index.html", dir.display()));
            }
            Some(dir)
        }
        None => {
            let dir = manifest.join("../../../frontend/dist");
            dir.join("index.html").is_file().then_some(dir)
        }
    };
    let mut files = Vec::new();
    if let Some(dir) = &dir {
        println!("cargo::rerun-if-changed={}", dir.display());
        walk(dir, dir, &mut files)?;
    }
    files.sort();
    let mut code = String::from("&[\n");
    for (name, path) in &files {
        let path = path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let path = path
            .to_str()
            .ok_or_else(|| format!("{} is not UTF-8", path.display()))?;
        writeln!(code, "    ({name:?}, include_bytes!({path:?})),").map_err(|e| e.to_string())?;
    }
    code.push(']');
    let out = PathBuf::from(env("OUT_DIR")?).join("web.rs");
    std::fs::write(&out, code).map_err(|e| format!("{}: {e}", out.display()))
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}

/// Adds every file under `dir` to `files`, named by its path from `root`
/// with `/` between the parts.
fn walk(root: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        if path.is_dir() {
            walk(root, &path, files)?;
            continue;
        }
        let name = path
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .components()
            .map(|c| {
                c.as_os_str()
                    .to_str()
                    .ok_or_else(|| format!("{} is not UTF-8", path.display()))
            })
            .collect::<Result<Vec<_>, _>>()?
            .join("/");
        files.push((name, path));
    }
    Ok(())
}
