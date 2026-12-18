//! AppBahn's entrypoint.
//!
//! - `appbahn controller` runs the controller against the cluster of the
//!   current kubeconfig, or the one it runs in.
//! - `appbahn manifests` prints, as YAML, the cluster-wide objects the
//!   controller needs: the `ResourceTemplate` CRD and the built-in roles.
//! - `appbahn ui` serves the web UI; its settings come from the environment
//!   (`APPBAHN_UI_*`, `APPBAHN_OIDC_*`).
//! - `appbahn manifests ui [--namespace <namespace>]` prints the UI's
//!   ServiceAccount and its read-only roles.
//! - `appbahn render <instance>` prints, as YAML, the objects the
//!   controller would apply for an instance, with its template and what it
//!   reads taken from the cluster of the current kubeconfig.
//! - `appbahn lint <files>…` runs the controller's checks on templates.
//! - `appbahn --version` prints the version.

mod cluster;
mod documents;
mod lint;
mod render;

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// AppBahn: templates in, running backing services out.
#[derive(Debug, Parser)]
#[command(name = "appbahn", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Runs the controller against the cluster of the current kubeconfig, or
    /// the one it runs in.
    Controller,
    /// Serves the web UI; its settings come from the environment.
    Ui,
    /// Prints, as YAML, the cluster-wide objects the controller needs.
    Manifests {
        #[command(subcommand)]
        of: Option<Manifests>,
    },
    /// Prints, as YAML, the objects the controller would apply for an
    /// instance: its template, the contracts and what it reads come from
    /// the cluster of the kubeconfig's context, and the instance gets its
    /// defaults and checks from the API server in a dry run.
    Render {
        /// A YAML file with one instance of a kind a template in the
        /// cluster generates.
        instance: PathBuf,
        /// Prints secret values instead of masking them: those of the
        /// binding Secret, and those of the resources that fill the
        /// instance's slots.
        #[arg(long)]
        show_secrets: bool,
        /// The kubeconfig, instead of KUBECONFIG or ~/.kube/config.
        #[arg(long, value_name = "FILE")]
        kubeconfig: Option<PathBuf>,
        /// The kubeconfig's context, instead of its current one.
        #[arg(long, value_name = "NAME")]
        context: Option<String>,
    },
    /// Checks templates as the controller does: prints each fault as
    /// <file>:<line>:<column>: <message> and exits 1 when there is one.
    Lint {
        /// YAML files with ResourceTemplates, and the Contracts they provide.
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum Manifests {
    /// Prints the UI's ServiceAccount and its read-only roles.
    Ui {
        /// The namespace the UI runs in.
        #[arg(long, default_value = appbahn_ui::rbac::NAMESPACE)]
        namespace: String,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Controller => serve("the controller", appbahn_controller::start()),
        Command::Ui => serve("the UI", appbahn_ui::start()),
        Command::Manifests { of: None } => print(&appbahn_controller::manifests()),
        Command::Manifests {
            of: Some(Manifests::Ui { namespace }),
        } => print(&appbahn_ui::rbac::manifests(&namespace)),
        Command::Render {
            instance,
            show_secrets,
            kubeconfig,
            context,
        } => render(&render::Request {
            instance,
            show_secrets,
            kubeconfig,
            context,
        }),
        Command::Lint { files } => {
            let faults = lint::lint(&files);
            let mut out = std::io::stdout().lock();
            for fault in &faults {
                let _ = writeln!(out, "{fault}");
            }
            if faults.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

fn render(request: &render::Request) -> ExitCode {
    let rendered = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the runtime: {e}"))
        .and_then(|runtime| runtime.block_on(render::render(request)));
    let rendering = match rendered {
        Ok(rendering) => rendering,
        Err(fault) => {
            eprintln!("appbahn: {fault}");
            return ExitCode::FAILURE;
        }
    };
    let printed = print(&rendering.objects);
    for note in &rendering.notes {
        eprintln!("appbahn: {note}");
    }
    if rendering.failed {
        ExitCode::FAILURE
    } else {
        printed
    }
}

fn print(objects: &[serde_json::Value]) -> ExitCode {
    let mut out = std::io::stdout().lock();
    for object in objects {
        let written = serde_saphyr::to_string(object)
            .map_err(|e| e.to_string())
            .and_then(|yaml| write!(out, "---\n{yaml}").map_err(|e| e.to_string()));
        if let Err(e) = written {
            eprintln!("appbahn: cannot write the objects: {e}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

/// Runs a server until it stops, logging to stderr.
fn serve<E: std::fmt::Display>(
    what: &str,
    server: impl std::future::Future<Output = Result<(), E>>,
) -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .init();
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("appbahn: cannot start the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(server) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("appbahn: {what} stopped: {e}");
            ExitCode::FAILURE
        }
    }
}
