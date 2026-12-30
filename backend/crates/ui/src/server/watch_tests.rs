//! What the websocket's first messages cost for a namespace of 50 instances:
//! how many access reviews they wait for, one after another. Each review of
//! the stand-in reviewer takes one round on a paused clock, so the time the
//! messages take is the number of rounds, whatever the load of the machine
//! the test runs on.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::http::{Method, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use futures::StreamExt;

use super::{App, Part};
use crate::access::{Answer, Question, Reviewer, Reviews};
use crate::cache::Cache;
use crate::catalog::Catalog;
use crate::config::{Config, Oidc};
use crate::instances::Related;
use crate::namespace::Instances;
use crate::oidc::Provider;
use crate::projects::Projects;
use crate::session::{Sealer, User};

/// How long one review takes.
const ROUND: Duration = Duration::from_millis(100);

/// The namespace of 50 instances.
const NAMESPACE: &str = "big";

/// Templates of kinds with instances only in namespaces of their own, as
/// in a cluster where other teams work.
const OTHERS: usize = 20;

/// A reviewer that answers as the cluster does for a person with the
/// `viewer` role in [`NAMESPACE`] only, who may list templates and get
/// the project of [`NAMESPACE`], after
/// [`ROUND`]; counts the reviews and keeps their questions.
#[derive(Default)]
struct Viewer {
    asked: AtomicUsize,
    questions: Mutex<Vec<Question>>,
}

impl Reviewer for Arc<Viewer> {
    async fn review(&self, _: &User, question: &Question) -> Result<Answer, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.questions
            .lock()
            .expect("the questions")
            .push(question.clone());
        tokio::time::sleep(ROUND).await;
        let reads = ["get", "list", "watch"].contains(&question.verb.as_str());
        let templates = question.resource == "resourcetemplates" && question.namespace.is_empty();
        let project = question.resource == "projects" && question.name == NAMESPACE;
        Ok(Answer {
            allowed: question.namespace == NAMESPACE || ((templates || project) && reads),
            reason: String::new(),
        })
    }
}

fn list(items: Vec<Value>) -> Value {
    json!({"apiVersion": "v1", "kind": "List", "metadata": {"resourceVersion": "1"}, "items": items})
}

fn condition(type_: &str) -> Value {
    json!({"type": type_, "status": "True", "reason": type_, "message": "",
           "lastTransitionTime": "2026-12-06T10:00:00Z", "observedGeneration": 1})
}

fn template(name: &str, kind: &str, plural: &str, spec: &Value) -> Value {
    let mut template = json!({
        "apiVersion": "appbahn.cloud/v1alpha1", "kind": "ResourceTemplate",
        "metadata": {"name": name, "generation": 1, "resourceVersion": "1", "uid": name},
        "spec": {
            "crd": {"group": "templates.example.com", "kind": kind, "plural": plural, "version": "v1"},
            "templateVersion": "1.0.0",
        },
        "status": {"conditions": [condition("Accepted"), condition("RequirementsMet")]},
    });
    for (key, value) in spec.as_object().into_iter().flatten() {
        template["spec"][key] = value.clone();
    }
    template
}

fn instance(kind: &str, name: &str, namespace: &str, status: Value) -> Value {
    let mut status = status;
    status["observedGeneration"] = json!(1);
    status["conditions"] = json!([condition("Rendered"), condition("Ready")]);
    json!({
        "apiVersion": "templates.example.com/v1", "kind": kind,
        "metadata": {"name": name, "namespace": namespace, "generation": 1, "resourceVersion": "1",
                     "uid": format!("{namespace}-{name}"), "creationTimestamp": "2026-12-06T10:00:00Z"},
        "spec": {},
        "status": status,
    })
}

/// The cluster: ten apps in [`NAMESPACE`], each using four databases of its
/// own, each database with a secret output and a Deployment; `others`
/// kinds with an instance each in a namespace of its own; a project per
/// namespace.
fn objects(others: usize) -> BTreeMap<String, Value> {
    let mut templates = vec![
        template(
            "db",
            "Db",
            "dbs",
            &json!({"tenancy": {"contract": "db/v1"}, "provides": ["db/v1"]}),
        ),
        template("app", "App", "apps", &json!({"ui": {"category": "app"}})),
    ];
    let mut dbs = Vec::new();
    let mut apps = Vec::new();
    let mut deployments = Vec::new();
    for app in 0..10 {
        let mut uses = Vec::new();
        for n in 0..4 {
            let name = format!("db-{app}-{n}");
            dbs.push(instance(
                "Db",
                &name,
                NAMESPACE,
                json!({
                    "bindingSecret": format!("{name}-binding"),
                    "outputs": [{"name": "host", "secret": false, "value": name}, {"name": "password", "secret": true}],
                    "objects": [{"apiVersion": "apps/v1", "kind": "Deployment", "name": name, "manifest": "db"}],
                }),
            ));
            deployments.push(json!({
                "apiVersion": "apps/v1", "kind": "Deployment",
                "metadata": {"name": name, "namespace": NAMESPACE, "resourceVersion": "1", "uid": format!("d-{name}")},
                "spec": {"replicas": 1, "selector": {}, "template": {"spec": {"containers": [{"name": "db", "image": "db"}]}}},
                "status": {"replicas": 1, "updatedReplicas": 1, "readyReplicas": 1},
            }));
            uses.push(json!({"slot": format!("db{n}"), "kind": "Db", "name": name, "ready": true}));
        }
        apps.push(instance(
            "App",
            &format!("app-{app}"),
            NAMESPACE,
            json!({"dependencies": uses}),
        ));
    }
    let project = |name: &str| {
        json!({
            "apiVersion": "appbahn.cloud/v1alpha1", "kind": "Project",
            "metadata": {"name": name, "resourceVersion": "1", "uid": format!("p-{name}"), "generation": 1},
            "spec": {"owners": ["team"], "environments": [{"name": "dev", "targets": [{"namespace": name}]}]},
            "status": {"observedGeneration": 1, "environments": [{"name": "dev", "namespace": name, "ready": true}]},
        })
    };
    let namespace = |name: &str| json!({"apiVersion": "v1", "kind": "Namespace", "metadata": {"name": name, "resourceVersion": "1"}});
    let mut namespaces = vec![namespace(NAMESPACE)];
    let mut projects = vec![project(NAMESPACE)];
    let mut found = BTreeMap::from([
        ("/apis/templates.example.com/v1/dbs".to_owned(), list(dbs)),
        ("/apis/templates.example.com/v1/apps".to_owned(), list(apps)),
        ("/apis/apps/v1/deployments".to_owned(), list(deployments)),
    ]);
    for other in 0..others {
        let (kind, plural, at) = (
            format!("Other{other}"),
            format!("others{other}"),
            format!("team-{other}"),
        );
        templates.push(template(
            &format!("other-{other}"),
            &kind,
            &plural,
            &json!({}),
        ));
        found.insert(
            format!("/apis/templates.example.com/v1/{plural}"),
            list(vec![instance(&kind, "one", &at, json!({}))]),
        );
        namespaces.push(namespace(&at));
        projects.push(project(&at));
    }
    found.insert(
        "/apis/appbahn.cloud/v1alpha1/resourcetemplates".into(),
        list(templates),
    );
    found.insert("/api/v1/namespaces".into(), list(namespaces));
    found.insert(
        "/apis/appbahn.cloud/v1alpha1/projects".into(),
        list(projects),
    );
    found
}

/// The stand-in API server: lists from `objects`, an empty list of anything
/// else, and every watch held open.
async fn cluster(
    State(objects): State<Arc<BTreeMap<String, Value>>>,
    method: Method,
    uri: Uri,
) -> Response {
    let watching = uri
        .query()
        .is_some_and(|q| q.split('&').any(|p| p == "watch=true" || p == "watch=1"));
    if watching {
        let open = futures::stream::pending::<Result<Bytes, Infallible>>();
        return (
            [(CONTENT_TYPE, "application/json")],
            Body::from_stream(open),
        )
            .into_response();
    }
    if method != Method::GET {
        return axum::http::StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let found = objects
        .get(uri.path())
        .cloned()
        .unwrap_or_else(|| list(Vec::new()));
    axum::Json(found).into_response()
}

/// The cache of the cluster with `others` other teams' kinds, filled from
/// the stand-in, on a runtime of its own that keeps running on its own
/// thread, so the test's clock can stop without stopping the cache's.
fn filled_cache(others: usize) -> Cache {
    let (sent, cache) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("a port");
            let addr = listener.local_addr().expect("an address");
            let routes = axum::Router::new()
                .fallback(cluster)
                .with_state(Arc::new(objects(others)));
            tokio::spawn(async move { axum::serve(listener, routes).await });
            let mut kube = kube::Config::new(format!("http://{addr}").parse().expect("a URL"));
            kube.root_cert = Some(Vec::new());
            let cache = Cache::start(kube::Client::try_from(kube).expect("a client"));
            let filled = async {
                loop {
                    let dbs = cache.instances("dbs.templates.example.com").len();
                    let apps = cache.instances("apps.templates.example.com").len();
                    let kinds = cache.kinds().len();
                    let deployments = cache.nodes(NAMESPACE).len();
                    let projects = cache.projects().len();
                    if (dbs, apps, kinds, deployments, projects)
                        == (40, 10, others + 2, 40, others + 1)
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            tokio::time::timeout(Duration::from_secs(60), filled)
                .await
                .expect("the cache fills within a minute");
            sent.send(cache).expect("the test waits");
            std::future::pending::<()>().await;
        });
    });
    cache.recv().expect("the cache")
}

fn app(cache: Cache, viewer: &Arc<Viewer>) -> App<Arc<Viewer>> {
    with_reviews(cache, Reviews::new(viewer.clone()))
}

/// The app on `cache`, with the answers of `reviews`.
fn with_reviews(cache: Cache, reviews: Reviews<Arc<Viewer>>) -> App<Arc<Viewer>> {
    let config = Config {
        listen: "127.0.0.1:0".parse().expect("an address"),
        url: "http://ui.test".into(),
        oidc: Oidc {
            issuer: "http://issuer.test".into(),
            client_id: "appbahn-ui".into(),
            client_secret: None,
            ca_file: None,
            scopes: vec!["openid".into()],
        },
        session_key: None,
        scripts: Vec::new(),
    };
    App {
        provider: Provider::new(config.oidc.clone(), config.redirect_uri()).expect("a provider"),
        sealer: Sealer::random(),
        cache,
        reviews,
        kube: kube::Config::new("http://cluster.test".parse().expect("a URL")),
        config,
    }
}

/// The websocket's messages for [`NAMESPACE`] as `person` sees them, and
/// how many rounds of reviews passed until the instances, and until all of
/// them, were ready.
async fn messages(
    app: &App<Arc<Viewer>>,
    person: &User,
) -> (Catalog, Projects, Instances, u128, u128) {
    let rounds = |start: tokio::time::Instant| start.elapsed().as_millis() / ROUND.as_millis();
    let start = tokio::time::Instant::now();
    let mut parts = app.updates(person, Some(NAMESPACE), None, None, false);
    let (mut catalog, mut projects, mut instances, mut instances_after) = (None, None, None, 0);
    while let Some(part) = parts.next().await {
        match part {
            Part::Catalog(c) => catalog = Some(c),
            Part::Projects(p) => projects = Some(p),
            Part::Instances(i) => {
                instances = Some(i);
                instances_after = rounds(start);
            }
            Part::OwnInstances(_) | Part::Panel(_) | Part::Diff(_) => {
                panic!("a part not asked for")
            }
        }
    }
    (
        catalog.expect("the catalog"),
        projects.expect("the projects"),
        instances.expect("the instances"),
        instances_after,
        rounds(start),
    )
}

/// The websocket's first messages for a namespace of 50 instances wait for
/// two reviews one after another, however many they make, and the next
/// messages, with every answer reused, for none.
#[test]
fn the_first_messages_of_50_instances_wait_for_two_reviews_in_a_row() {
    let cache = filled_cache(OTHERS);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        let viewer = Arc::new(Viewer::default());
        let app = app(cache, &viewer);
        let person = User {
            username: "viewer".into(),
            groups: vec!["system:authenticated".into()],
            ..User::default()
        };

        let work = std::time::Instant::now();
        let (catalog, projects, instances, instances_after, rounds) = messages(&app, &person).await;
        let asked = viewer.asked.load(Ordering::SeqCst);
        eprintln!(
            "the first messages made {asked} reviews in {rounds} rounds, the instances in \
             {instances_after}, and {:?} of work",
            work.elapsed(),
        );

        assert_eq!(instances.instances.len(), 50);
        assert_eq!(instances.canvas.nodes.len(), 50);
        assert_eq!(instances.canvas.edges.len(), 40);
        assert!(instances.denied.is_empty(), "{:?}", instances.denied);
        assert!(
            instances
                .instances
                .iter()
                .all(|i| i.edit.as_ref().is_some_and(|a| a.allowed)),
        );
        assert_eq!(
            instances
                .instances
                .iter()
                .filter(|i| i.reveal.as_ref().is_some_and(|r| r.allowed))
                .count(),
            40,
        );
        assert!(
            instances
                .instances
                .iter()
                .flat_map(|i| &i.workloads)
                .count()
                == 40,
            "every database shows its Deployment",
        );
        assert_eq!(catalog.templates.len(), OTHERS + 2);
        assert_eq!(
            catalog.templates.iter().map(|t| t.instances).sum::<usize>(),
            50,
            "the viewer counts only the instances in their namespace",
        );
        assert_eq!(projects.projects.len(), 1);
        assert!(
            rounds <= 2,
            "the first messages waited for {rounds} rounds of reviews"
        );
        assert!(
            instances_after <= 2,
            "the instances waited for {instances_after} rounds"
        );

        let (_, _, again, instances_after, rounds) = messages(&app, &person).await;
        assert_eq!((instances_after, rounds), (0, 0));
        assert_eq!(viewer.asked.load(Ordering::SeqCst), asked);
        assert!(again == instances);
    });
}

/// Whether `question` is about [`NAMESPACE`] and, when it asks whether the
/// person may list a generated kind, about one with instances there.
fn about_the_namespace(question: &Question) -> bool {
    let own_kinds = ["dbs", "apps"];
    question.namespace == NAMESPACE
        && (question.group != "templates.example.com"
            || own_kinds.contains(&question.resource.as_str()))
}

/// The first `instances` message of a connection asks only about the
/// namespace's own instances: once a visit has answered those, it waits for
/// no review, however many kinds and namespaces other teams made since. The
/// complete message, which asks about those, follows.
#[test]
fn the_first_instances_of_a_namespace_ask_only_about_it() {
    let small = filled_cache(0);
    let grown = filled_cache(OTHERS);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        let person = User {
            username: "viewer".into(),
            groups: vec!["system:authenticated".into()],
            ..User::default()
        };
        let questions = |viewer: &Viewer| viewer.questions.lock().expect("the questions").clone();

        // Asked with nothing answered, its questions are all about the
        // namespace and its own kinds.
        let viewer = Arc::new(Viewer::default());
        let cold = app(grown, &viewer);
        let own = cold
            .own_instances(&person, NAMESPACE)
            .await
            .expect("the namespace's instances");
        let asked = questions(&viewer);
        let elsewhere: Vec<_> = asked.iter().filter(|q| !about_the_namespace(q)).collect();
        assert!(elsewhere.is_empty(), "asked about more: {elsewhere:?}");
        assert_eq!(own.canvas.nodes.len(), 50);
        assert_eq!(own.canvas.edges.len(), 40);
        let App { cache: grown, .. } = cold;

        // A visit while the other teams had made nothing.
        let viewer = Arc::new(Viewer::default());
        let earlier = app(small, &viewer);
        let (_, _, before, _, _) = messages(&earlier, &person).await;
        let App { reviews, .. } = earlier;
        let asked = viewer.asked.load(Ordering::SeqCst);

        // The next visit, after other teams made 20 kinds in namespaces of
        // their own.
        let next = with_reviews(grown, reviews);
        let own = next
            .own_instances(&person, NAMESPACE)
            .await
            .expect("the namespace's instances");
        assert_eq!(
            viewer.asked.load(Ordering::SeqCst),
            asked,
            "the first instances asked: {:?}",
            &questions(&viewer)[asked..],
        );
        assert!(own.instances == before.instances);

        // On the websocket, they come before the complete ones, which ask
        // about the new kinds.
        let start = tokio::time::Instant::now();
        let mut parts = next.updates(&person, Some(NAMESPACE), None, None, true);
        let (mut first, mut complete) = (None, None);
        while let Some(part) = parts.next().await {
            match part {
                Part::OwnInstances(own) => {
                    assert!(complete.is_none(), "the complete instances came first");
                    first = Some((own.expect("the namespace's instances"), start.elapsed()));
                }
                Part::Instances(i) => complete = Some((i, start.elapsed())),
                Part::Catalog(_) | Part::Projects(_) => {}
                Part::Panel(_) | Part::Diff(_) => panic!("a part not asked for"),
            }
        }
        let (first, first_after) = first.expect("the first instances");
        let (complete, complete_after) = complete.expect("the complete instances");
        assert_eq!(first_after, Duration::ZERO, "the first instances waited");
        assert!(
            complete_after >= ROUND,
            "the complete instances asked nothing new"
        );
        assert!(
            questions(&viewer)[asked..]
                .iter()
                .any(|q| q.namespace == NAMESPACE && q.resource.starts_with("others")),
            "the complete instances ask about the new kinds",
        );
        assert_eq!(first.canvas.nodes.len(), 50);
        assert_eq!(first.canvas.edges.len(), 40);
        assert!(first.canvas == complete.canvas);
        assert!(first.instances == complete.instances);
        assert!(complete.instances == before.instances);
        assert!(complete.denied.is_empty(), "{:?}", complete.denied);
    });
}
