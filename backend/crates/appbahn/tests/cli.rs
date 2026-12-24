//! `appbahn lint`, run as a template author runs it: the binary, on files;
//! and `appbahn render`, which reads a cluster, refusing to read any other
//! than the one it is given. What it renders, the end-to-end tests check
//! against a cluster.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A directory of files for one test.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "appbahn-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("a directory");
        Dir(dir)
    }

    /// Writes a file, and returns its path.
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, text).expect("write the file");
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What a run of the binary gave.
struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn appbahn(args: &[&Path]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_appbahn"))
        .args(args)
        .output()
        .expect("run appbahn");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn arg(text: &str) -> &Path {
    Path::new(text)
}

/// A template rendering a database operator's custom resource: ready when
/// its status says so, and providing `toy/v1` from its status and the
/// Secret it names.
const DATABASE: &str = r#"apiVersion: appbahn.cloud/v1alpha1
kind: ResourceTemplate
metadata:
  name: toydb
spec:
  crd:
    group: templates.example.com
    kind: ToyDb
    plural: toydbs
    version: v1
  templateVersion: 1.0.0
  parameters:
    type: object
    properties:
      size:
        type: string
        default: small
  manifests:
    - id: db
      template:
        apiVersion: db.example.com/v1
        kind: Database
        metadata:
          name: ${resource.metadata.name}
        spec:
          size: ${params.size}
    - id: settings
      template:
        apiVersion: v1
        kind: ConfigMap
        metadata:
          name: ${resource.metadata.name}-settings
        data:
          database: ${db.metadata.uid}
  readyWhen: ${has(db.status.ready) && db.status.ready}
  provides:
    - toy/v1
  outputs:
    host: ${db.status.host}
    port: "5432"
    database: app
    username: app
    password: ${secret(db.status.secretName).password}
"#;

const CONTRACT: &str = r"apiVersion: appbahn.cloud/v1alpha1
kind: Contract
metadata:
  name: toy-v1
spec:
  keys:
    - name: host
    - name: port
    - name: database
    - name: username
    - name: password
      secret: true
";

/// Lints one template file, with the contract `toy/v1` next to it.
fn lint(dir: &Dir, template: &str) -> Run {
    let file = dir.file("template.yaml", template);
    let contract = dir.file("contract.yaml", CONTRACT);
    appbahn(&[arg("lint"), &file, &contract])
}

/// The one line `lint` prints for the template: its file, line and column,
/// and the message.
fn fault(dir: &Dir, template: &str) -> (usize, usize, String) {
    let run = lint(dir, template);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let lines: Vec<&str> = run.stdout.lines().collect();
    let [line] = lines.as_slice() else {
        panic!("one line expected: {}", run.stdout)
    };
    let file = dir.0.join("template.yaml").display().to_string();
    let rest = line
        .strip_prefix(&format!("{file}:"))
        .unwrap_or_else(|| panic!("{line} names the file"));
    let mut parts = rest.splitn(3, ':');
    let number = |p: Option<&str>| p.and_then(|p| p.parse().ok()).expect("a number");
    let row = number(parts.next());
    let column = number(parts.next());
    (
        row,
        column,
        parts.next().unwrap_or_default().trim().to_owned(),
    )
}

#[test]
fn lint_passes_a_valid_template_silently() {
    let dir = Dir::new();
    let run = lint(&dir, DATABASE);
    assert_eq!((run.code, run.stdout.as_str()), (0, ""), "{}", run.stderr);
}

#[test]
fn lint_checks_required_crds_and_shows_a_malformed_one_at_its_line() {
    let dir = Dir::new();
    let required = |api_version: &str| {
        DATABASE.replace(
            "  templateVersion: 1.0.0\n",
            &format!(
                "  templateVersion: 1.0.0\n  installHint: https://example.com/install\n  requiredCRDs:\n    - apiVersion: {api_version}\n      kind: Database\n"
            ),
        )
    };
    let run = lint(&dir, &required("db.example.com/v1"));
    assert_eq!(run.code, 0, "{}", run.stdout);
    let (line, column, message) = fault(&dir, &required("db.example.com"));
    assert_eq!((line, column), (14, 19), "{message}");
    assert!(message.starts_with("InvalidRequirement: "), "{message}");
    assert!(message.contains("requiredCRDs[0].apiVersion"), "{message}");
}

#[test]
fn lint_shows_an_invalid_parameter_schema_at_its_line() {
    let dir = Dir::new();
    let (line, column, message) = fault(&dir, &DATABASE.replace("type: string", "type: text"));
    assert_eq!((line, column), (16, 15), "{message}");
    assert!(message.starts_with("InvalidSchema: "), "{message}");
    assert!(message.contains("parameters.properties.size"), "{message}");
}

#[test]
fn lint_passes_outputs_from_a_secret_and_refuses_one_that_gives_no_map() {
    let dir = Dir::new();
    let listing = DATABASE.replace(
        "    password: ${secret(db.status.secretName).password}\n",
        "    password: ${secret(db.status.secretName).password}\noutputsFrom: ${secret(db.status.secretName)}\n",
    );
    let listing = listing.replace("\noutputsFrom", "\n  outputsFrom");
    let run = lint(&dir, &listing);
    assert_eq!((run.code, run.stdout.as_str()), (0, ""), "{}", run.stderr);
    let (line, _, message) = fault(
        &dir,
        &listing.replace(
            "outputsFrom: ${secret(db.status.secretName)}",
            "outputsFrom: ${params.size}",
        ),
    );
    assert_eq!(line, 44, "{message}");
    assert!(
        message.starts_with("InvalidOutput: outputsFrom"),
        "{message}"
    );
}

#[test]
fn lint_shows_an_expression_that_does_not_type_check_at_its_line() {
    let dir = Dir::new();
    let (line, column, message) = fault(
        &dir,
        &DATABASE.replace("size: ${params.size}", "size: ${params.size + 1}"),
    );
    assert_eq!((line, column), (26, 17), "{message}");
    assert!(message.starts_with("InvalidExpression: "), "{message}");
    assert!(message.contains("params.size + 1"), "{message}");
}

#[test]
fn lint_shows_a_reference_to_a_missing_manifest_at_its_line() {
    let dir = Dir::new();
    let (line, column, message) = fault(
        &dir,
        &DATABASE.replace("${db.metadata.uid}", "${cache.metadata.uid}"),
    );
    assert_eq!((line, column), (34, 21), "{message}");
    assert!(message.starts_with("UnknownManifest: "), "{message}");
    assert!(message.contains("\"cache\""), "{message}");
}

#[test]
fn lint_shows_a_missing_contract_output_at_the_contract() {
    let dir = Dir::new();
    let (line, column, message) = fault(&dir, &DATABASE.replace("    username: app\n", ""));
    assert_eq!((line, column), (37, 7), "{message}");
    assert!(message.starts_with("MissingOutput: "), "{message}");
    assert!(message.contains("\"username\""), "{message}");
}

#[test]
fn lint_shows_a_secret_outside_a_secret_at_its_line() {
    let dir = Dir::new();
    let (line, column, message) = fault(
        &dir,
        &DATABASE.replace(
            "database: ${db.metadata.uid}",
            "password: ${secret(db.status.secretName).password}",
        ),
    );
    assert_eq!((line, column), (34, 21), "{message}");
    assert!(message.starts_with("SecretOutsideSecret: "), "{message}");
    assert!(message.contains("data.password"), "{message}");
}

#[test]
fn lint_shows_invalid_yaml_and_checks_every_file() {
    let dir = Dir::new();
    let broken = dir.file("broken.yaml", "kind: [\n");
    let bad = dir.file(
        "bad.yaml",
        &DATABASE.replace("version: v1\n", "version: one\n"),
    );
    let contract = dir.file("contract.yaml", CONTRACT);
    let run = appbahn(&[arg("lint"), &broken, &bad, &contract]);
    assert_eq!(run.code, 1);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", run.stdout);
    assert!(
        lines[0].starts_with(&format!("{}:", broken.display())),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].starts_with(&format!("{}:10:14: InvalidCRD: ", bad.display())),
        "{}",
        lines[1]
    );
}

/// A template with the slot `db` of `toy/v1`, whose host lands in a
/// ConfigMap.
const CONSUMER: &str = r"apiVersion: appbahn.cloud/v1alpha1
kind: ResourceTemplate
metadata:
  name: shop
spec:
  crd:
    group: templates.example.com
    kind: Shop
    plural: shops
    version: v1
  templateVersion: 1.0.0
  requires:
    db:
      contract: toy/v1
  manifests:
    - id: config
      template:
        apiVersion: v1
        kind: ConfigMap
        metadata:
          name: ${resource.metadata.name}
        data:
          host: ${deps.db.outputs.host}
          binding: ${deps.db.bindingSecret}
";

#[test]
fn lint_refuses_an_output_a_slot_contract_does_not_have() {
    let dir = Dir::new();
    let file = dir.file("template.yaml", CONSUMER);
    let contract = dir.file("contract.yaml", CONTRACT);
    let valid = appbahn(&[arg("lint"), &file, &contract]);
    assert_eq!(valid.code, 0, "{}", valid.stdout);
    let refused = lint(&dir, &CONSUMER.replace("outputs.host", "outputs.hostname"));
    assert_eq!(refused.code, 1);
    let said = format!("{}{}", refused.stdout, refused.stderr);
    assert!(said.contains("UnknownOutput"), "{said}");
}

/// A kubeconfig whose one context, `dev`, names a server where nothing
/// listens.
const KUBECONFIG: &str = r"apiVersion: v1
kind: Config
current-context: dev
clusters:
  - name: dev
    cluster:
      server: https://127.0.0.1:9
contexts:
  - name: dev
    context:
      cluster: dev
      user: dev
users:
  - name: dev
    user:
      token: dev
";

/// Runs `appbahn render` on an instance with these arguments, where no
/// kubeconfig of the environment is found: `KUBECONFIG` names no file and
/// the home directory is the test's own.
fn render(dir: &Dir, args: &[&str]) -> Run {
    let instance = dir.file(
        "instance.yaml",
        "apiVersion: templates.example.com/v1\nkind: ToyDb\nmetadata:\n  name: shop\nspec: {}\n",
    );
    let out = Command::new(env!("CARGO_BIN_EXE_appbahn"))
        .arg("render")
        .arg(&instance)
        .args(args)
        .env("KUBECONFIG", dir.0.join("missing"))
        .env("HOME", &dir.0)
        .output()
        .expect("run appbahn");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

#[test]
fn render_reads_only_the_cluster_of_the_context_it_is_given() {
    let dir = Dir::new();
    let kubeconfig = dir.file("kubeconfig", KUBECONFIG);
    let kubeconfig = kubeconfig.to_str().expect("a path");

    // It reads the kubeconfig it is given, and fails at the server it names,
    // where nothing listens.
    let unreachable = render(&dir, &["--kubeconfig", kubeconfig]);
    assert_eq!(unreachable.code, 1, "{}", unreachable.stdout);
    assert!(
        (unreachable
            .stderr
            .contains("cannot list the ResourceTemplates")
            || unreachable.stderr.contains("cannot reach the cluster"))
            && !unreachable.stderr.contains("cannot use the kubeconfig"),
        "{}",
        unreachable.stderr
    );
    assert_eq!(unreachable.stdout, "");

    let missing = render(&dir, &["--kubeconfig", kubeconfig, "--context", "prod"]);
    assert_eq!(missing.code, 1, "{}", missing.stdout);
    assert!(
        missing.stderr.contains("cannot use the kubeconfig") && missing.stderr.contains("prod"),
        "{}",
        missing.stderr
    );

    let none = render(&dir, &[]);
    assert_eq!(none.code, 1, "{}", none.stdout);
    assert!(
        none.stderr.contains("cannot use the kubeconfig"),
        "{}",
        none.stderr
    );
}

#[test]
fn render_takes_no_template_file() {
    let dir = Dir::new();
    let template = dir.file("template.yaml", DATABASE);
    let run = render(&dir, &[template.to_str().expect("a path")]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(run.stderr.contains("unexpected argument"), "{}", run.stderr);
}

/// A template with a secret parameter, `git.token`, which it renders into
/// a Secret.
const REPO: &str = r#"apiVersion: appbahn.cloud/v1alpha1
kind: ResourceTemplate
metadata:
  name: repo
spec:
  crd:
    group: templates.example.com
    kind: Repo
    plural: repos
    version: v1
  templateVersion: 1.0.0
  parameters:
    type: object
    properties:
      git:
        type: object
        required: [url, token]
        properties:
          url:
            type: string
          token:
            type: string
            x-appbahn-secret: true
  manifests:
    - id: creds
      template:
        apiVersion: v1
        kind: Secret
        metadata:
          name: ${resource.metadata.name}-git
        stringData:
          token: ${params.git.token}
    - id: config
      template:
        apiVersion: v1
        kind: ConfigMap
        metadata:
          name: ${resource.metadata.name}
        data:
          url: ${params.git.url}
"#;

#[test]
fn lint_shows_a_secret_parameter_outside_a_secret_at_its_line() {
    let dir = Dir::new();
    let run = lint(&dir, REPO);
    assert_eq!((run.code, run.stdout.as_str()), (0, ""), "{}", run.stderr);
    let (line, column, message) = fault(
        &dir,
        &REPO.replace("url: ${params.git.url}", "url: ${params.git.token}"),
    );
    assert_eq!((line, column), (40, 16), "{message}");
    assert!(message.starts_with("SecretOutsideSecret: "), "{message}");
    assert!(message.contains("data.url"), "{message}");
    assert!(
        message.contains("the secret parameter git.token"),
        "{message}"
    );
}
