//! AppBahn's web UI backend. It serves the web app built into the binary,
//! signs people in with OpenID Connect and keeps their session in a sealed
//! cookie, so it holds no state of its own. Reads come from one shared informer cache,
//! filled with the UI's read-only ServiceAccount and filtered per person by
//! `SubjectAccessReview`s; anything else goes to the API server with the
//! person's own ID token.

pub mod access;
pub mod cache;
pub mod canvas;
pub mod catalog;
pub mod changes;
pub mod config;
pub mod diff;
pub mod instances;
pub mod jwt;
pub mod layout;
pub mod namespace;
pub mod object;
pub mod oidc;
pub mod panel;
pub mod projects;
pub mod quotas;
pub mod rbac;
pub mod search;
pub mod server;
pub mod session;
pub mod status;
pub mod volumes;
mod watching;
pub mod why;
pub mod workloads;

use std::sync::Arc;

use kube::Client;

pub use config::Config;

/// Reads the settings from the environment, connects to the cluster of the
/// current kubeconfig or the one the process runs in, and serves the UI until
/// a signal stops it.
pub async fn start() -> Result<(), String> {
    let config = Config::from_env(|name| std::env::var(name).ok())?;
    let kube = kube::Config::infer()
        .await
        .map_err(|e| format!("cannot find the cluster: {e}"))?;
    run(config, kube).await
}

/// Serves the UI with these settings, reaching the cluster with `kube`.
pub async fn run(config: Config, kube: kube::Config) -> Result<(), String> {
    if !server::has_web_app() {
        return Err(
            "this binary was built without the web app: build frontend/, then appbahn".to_owned(),
        );
    }
    let client =
        Client::try_from(kube.clone()).map_err(|e| format!("cannot reach the cluster: {e}"))?;
    let sealer = match &config.session_key {
        Some(key) => session::Sealer::new(key),
        None => {
            tracing::warn!(
                "APPBAHN_UI_SESSION_KEY is not set: sessions end when the UI restarts, and replicas do not share them"
            );
            session::Sealer::random()
        }
    };
    let provider = oidc::Provider::new(config.oidc.clone(), config.redirect_uri())?;
    let app = Arc::new(server::App {
        provider,
        sealer,
        cache: cache::Cache::start(client.clone()),
        reviews: access::Reviews::new(access::ClusterReviewer(client)),
        kube,
        config,
    });
    let listener = tokio::net::TcpListener::bind(app.config.listen)
        .await
        .map_err(|e| format!("cannot listen on {}: {e}", app.config.listen))?;
    tracing::info!(listen = %app.config.listen, url = %app.config.url, "UI running");
    axum::serve(listener, server::router(app))
        .with_graceful_shutdown(stopped())
        .await
        .map_err(|e| format!("the server stopped: {e}"))
}

/// Resolves on SIGINT or SIGTERM.
async fn stopped() {
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = term => {}
    }
}
