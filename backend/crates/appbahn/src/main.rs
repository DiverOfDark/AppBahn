//! AppBahn entrypoint. For now it only reports its version.

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => println!("appbahn {}", env!("CARGO_PKG_VERSION")),
        _ => println!("appbahn {}: nothing to run yet", env!("CARGO_PKG_VERSION")),
    }
}
