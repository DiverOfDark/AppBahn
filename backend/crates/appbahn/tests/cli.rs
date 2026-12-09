//! `appbahn render` and `appbahn lint`, run as a template author runs them:
//! the binary, on files.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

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

impl Run {
    /// The YAML documents it printed.
    fn objects(&self) -> Vec<Value> {
        serde_saphyr::from_multiple(&self.stdout).expect("YAML documents")
    }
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

const INSTANCE: &str = r"apiVersion: templates.example.com/v1
kind: ToyDb
metadata:
  name: shop
  namespace: orders
spec: {}
";

/// The database as the operator would have it: a uid, a ready status and
/// the Secret with its password.
const FIXTURES: &str = r"apiVersion: db.example.com/v1
kind: Database
metadata:
  name: shop
  uid: 7d1c-db
status:
  ready: true
  host: shop.orders.svc
  secretName: shop-app
---
apiVersion: v1
kind: Secret
metadata:
  name: shop-app
data:
  password: czNjcmV0
";

fn database(dir: &Dir) -> (PathBuf, PathBuf) {
    (
        dir.file("template.yaml", &format!("{DATABASE}---\n{CONTRACT}")),
        dir.file("instance.yaml", INSTANCE),
    )
}

fn by_kind<'a>(objects: &'a [Value], kind: &str) -> &'a Value {
    objects
        .iter()
        .find(|o| o["kind"] == kind)
        .unwrap_or_else(|| panic!("no {kind} in {objects:#?}"))
}

#[test]
fn render_prints_each_object_as_the_controller_applies_it() {
    let dir = Dir::new();
    let (template, instance) = database(&dir);
    let fixtures = dir.file("fixtures.yaml", FIXTURES);
    let run = appbahn(&[
        arg("render"),
        &template,
        &instance,
        arg("--fixtures"),
        &fixtures,
    ]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let objects = run.objects();
    let kinds: Vec<&str> = objects.iter().filter_map(|o| o["kind"].as_str()).collect();
    assert_eq!(kinds, ["Database", "ConfigMap", "Secret"]);
    assert_eq!(
        objects[0],
        json!({
            "apiVersion": "db.example.com/v1",
            "kind": "Database",
            "metadata": {
                "name": "shop",
                "namespace": "orders",
                "labels": {
                    "app.kubernetes.io/managed-by": "appbahn",
                    "appbahn.cloud/template": "toydb",
                },
                "annotations": {"appbahn.cloud/manifest": "db"},
                "ownerReferences": [{
                    "apiVersion": "templates.example.com/v1",
                    "kind": "ToyDb",
                    "name": "shop",
                    "controller": true,
                    "blockOwnerDeletion": true,
                }],
            },
            "spec": {"size": "small"},
        }),
        "the parameter's default applies, and the object is owned, labelled and annotated"
    );
    assert_eq!(
        objects[1]["data"]["database"], "7d1c-db",
        "a manifest reads another as the cluster has it"
    );
    assert!(
        objects[0].get("status").is_none(),
        "what the cluster sets is not applied"
    );

    // The same files render the same output, byte for byte.
    let again = appbahn(&[
        arg("render"),
        &template,
        &instance,
        arg("--fixtures"),
        &fixtures,
    ]);
    assert_eq!(run.stdout, again.stdout);
}

#[test]
fn render_takes_status_and_secrets_from_fixtures_and_masks_secret_values() {
    let dir = Dir::new();
    let (template, instance) = database(&dir);

    // Without fixtures, the ConfigMap waits for the database's uid, and no
    // binding Secret is written.
    let bare = appbahn(&[arg("render"), &template, &instance]);
    assert_eq!(bare.code, 0, "{}", bare.stderr);
    let kinds: Vec<Value> = bare.objects().iter().map(|o| o["kind"].clone()).collect();
    assert_eq!(kinds, [json!("Database")]);
    assert!(
        bare.stderr.contains("manifest \"settings\"")
            && bare.stderr.contains("db.metadata.uid")
            && bare.stderr.contains("--fixtures"),
        "{}",
        bare.stderr
    );

    // With the status, but not ready yet.
    let not_ready = dir.file(
        "not-ready.yaml",
        &FIXTURES.replace("ready: true", "ready: false"),
    );
    let waiting = appbahn(&[
        arg("render"),
        &template,
        &instance,
        arg("--fixtures"),
        &not_ready,
    ]);
    assert_eq!(waiting.code, 0, "{}", waiting.stderr);
    assert!(waiting.objects().iter().all(|o| o["kind"] != "Secret"));
    assert!(waiting.stderr.contains("not ready"), "{}", waiting.stderr);

    // Ready: the binding Secret has every key, the secret one masked.
    let fixtures = dir.file("fixtures.yaml", FIXTURES);
    let masked = appbahn(&[
        arg("render"),
        &template,
        &instance,
        arg("--fixtures"),
        &fixtures,
    ]);
    assert_eq!(masked.code, 0, "{}", masked.stderr);
    let objects = masked.objects();
    let binding = by_kind(&objects, "Secret");
    assert_eq!(binding["metadata"]["name"], "shop-toy-binding");
    assert_eq!(binding["type"], "servicebinding.io/toy");
    assert_eq!(
        binding["metadata"]["annotations"]["appbahn.cloud/contract"],
        "toy/v1"
    );
    let encoded = |s: &str| json!(STANDARD.encode(s));
    assert_eq!(
        binding["data"],
        json!({
            "host": encoded("shop.orders.svc"),
            "port": encoded("5432"),
            "database": encoded("app"),
            "username": encoded("app"),
            "password": "<masked>",
            "type": encoded("toy"),
        })
    );
    assert!(!masked.stdout.contains("s3cret") && !masked.stdout.contains("czNjcmV0"));

    let shown = appbahn(&[
        arg("render"),
        &template,
        &instance,
        arg("--fixtures"),
        &fixtures,
        arg("--show-secrets"),
    ]);
    assert_eq!(shown.code, 0, "{}", shown.stderr);
    let objects = shown.objects();
    assert_eq!(
        by_kind(&objects, "Secret")["data"]["password"],
        encoded("s3cret")
    );
}

#[test]
fn render_refuses_an_instance_of_another_kind_and_a_rejected_template() {
    let dir = Dir::new();
    let (template, _) = database(&dir);
    let other = dir.file(
        "other.yaml",
        &INSTANCE.replace("kind: ToyDb", "kind: Other"),
    );
    let run = appbahn(&[arg("render"), &template, &other]);
    assert_eq!(run.code, 1);
    assert!(
        run.stdout
            .starts_with(&format!("{}:2:7: ", other.display())),
        "{}",
        run.stdout
    );

    let alone = dir.file("alone.yaml", DATABASE);
    let instance = dir.file("instance.yaml", INSTANCE);
    let run = appbahn(&[arg("render"), &alone, &instance]);
    assert_eq!(run.code, 1);
    assert!(run.stdout.contains("UnknownContract"), "{}", run.stdout);
}

/// A template whose outputs read a Secret it renders itself.
const SELF_CONTAINED: &str = r#"apiVersion: appbahn.cloud/v1alpha1
kind: ResourceTemplate
metadata:
  name: toycache
spec:
  crd:
    group: templates.example.com
    kind: ToyDb
    plural: toydbs
    version: v1
  templateVersion: 1.0.0
  manifests:
    - id: credentials
      template:
        apiVersion: v1
        kind: Secret
        metadata:
          name: ${resource.metadata.name}-credentials
        stringData:
          password: hunter2
  provides:
    - toy/v1
  outputs:
    host: ${resource.metadata.name}.example
    port: "5432"
    database: app
    username: ${secret(credentials.metadata.name).username}
    password: ${secret(credentials.metadata.name).password}
"#;

#[test]
fn render_reads_a_secret_the_template_renders_with_its_fixture() {
    let dir = Dir::new();
    let template = dir.file("template.yaml", &format!("{SELF_CONTAINED}---\n{CONTRACT}"));
    let instance = dir.file("instance.yaml", INSTANCE);
    // What the cluster adds to the rendered Secret: a key an operator or a
    // webhook writes.
    let fixtures = dir.file(
        "fixtures.yaml",
        "apiVersion: v1\nkind: Secret\nmetadata:\n  name: shop-credentials\ndata:\n  username: YXBw\n",
    );
    let run = appbahn(&[
        arg("render"),
        &template,
        &instance,
        arg("--fixtures"),
        &fixtures,
        arg("--show-secrets"),
    ]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(!run.stderr.contains("waits"), "{}", run.stderr);
    let objects = run.objects();
    let binding = objects
        .iter()
        .find(|o| o["metadata"]["name"] == "shop-toy-binding")
        .unwrap_or_else(|| panic!("no binding Secret in {objects:#?}"));
    let encoded = |s: &str| json!(STANDARD.encode(s));
    assert_eq!(binding["data"]["password"], encoded("hunter2"));
    assert_eq!(binding["data"]["username"], encoded("app"));
}

#[test]
fn render_fails_on_a_secret_read_outside_the_namespace() {
    let dir = Dir::new();
    let template = dir.file(
        "template.yaml",
        &format!(
            "{}---\n{CONTRACT}",
            DATABASE.replace(
                "secret(db.status.secretName)",
                "secret('kube-system/' + db.status.secretName)"
            )
        ),
    );
    let instance = dir.file("instance.yaml", INSTANCE);
    let fixtures = dir.file("fixtures.yaml", FIXTURES);
    let run = appbahn(&[
        arg("render"),
        &template,
        &instance,
        arg("--fixtures"),
        &fixtures,
    ]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(run.stderr.contains("kube-system"), "{}", run.stderr);
}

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
