//! The OpenAPI document against the server: it describes every route the
//! server serves under `/api/` and `/auth/`, every answer the handlers give
//! has a status it lists and a body its schema allows, and the committed copy
//! the web app's client is generated from is current. The handlers run
//! against a stand-in for the API server and the identity provider.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header::{CONTENT_TYPE, COOKIE, ORIGIN};
use axum::http::{Method, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use futures::StreamExt;
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client as HttpClient;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use super::{App, now, openapi, router};
use crate::access::{ClusterReviewer, Reviews};
use crate::cache::Cache;
use crate::config::{Config, Oidc};
use crate::oidc::Provider;
use crate::session::{SESSION_COOKIE, Sealer, Session, User};

/// The committed document: `APPBAHN_UI_OPENAPI`, or the web app's copy.
fn committed_path() -> PathBuf {
    std::env::var_os("APPBAHN_UI_OPENAPI").map_or_else(
        || {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../frontend/src/lib/api/openapi.json")
        },
        PathBuf::from,
    )
}

/// The committed document is the one the backend builds now;
/// `UPDATE_OPENAPI=1` writes it.
#[test]
fn the_committed_document_is_the_one_the_backend_builds() {
    let built = openapi().to_pretty_json().expect("the document as JSON") + "\n";
    let path = committed_path();
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        std::fs::write(&path, &built)
            .unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == built,
        "{} is not the OpenAPI document the backend builds now: run `nix run .#api-client` and commit it",
        path.display()
    );
}

// --- The document's checks ----------------------------------------------------

/// The document as JSON.
fn document() -> Value {
    serde_json::to_value(openapi()).expect("the document as JSON")
}

/// The document's components with every object closed: an object may hold
/// only the properties its schema names, so a field the server sends but
/// the document does not describe fails too. The parts of an `allOf` stay
/// open, and the object that joins them is closed instead.
fn closed_components(doc: &Value) -> Value {
    fn refs_in_all_of(value: &Value, found: &mut BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    if key == "allOf" {
                        for part in child.as_array().into_iter().flatten() {
                            if let Some(name) = part["$ref"]
                                .as_str()
                                .and_then(|r| r.strip_prefix("#/components/schemas/"))
                            {
                                found.insert(name.to_owned());
                            }
                        }
                    }
                    refs_in_all_of(child, found);
                }
            }
            Value::Array(items) => items.iter().for_each(|i| refs_in_all_of(i, found)),
            _ => {}
        }
    }
    fn close(value: &mut Value, open: bool) {
        match value {
            Value::Object(map) => {
                if !open && (map.contains_key("properties") || map.contains_key("allOf")) {
                    map.insert("unevaluatedProperties".into(), Value::Bool(false));
                }
                for (key, child) in map.iter_mut() {
                    match (key.as_str(), child) {
                        ("allOf", Value::Array(parts)) => {
                            parts.iter_mut().for_each(|p| close(p, true));
                        }
                        (_, child) => close(child, false),
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|i| close(i, false)),
            _ => {}
        }
    }
    let mut components = doc["components"].clone();
    let mut extended = BTreeSet::new();
    refs_in_all_of(&components, &mut extended);
    if let Some(schemas) = components["schemas"].as_object_mut() {
        for (name, schema) in schemas.iter_mut() {
            close(schema, extended.contains(name));
        }
    }
    components
}

/// Checks a value against a schema of the document, which may refer to its
/// components; returns the errors.
fn errors(doc: &Value, schema: &Value, value: &Value) -> Vec<String> {
    let mut root = schema.clone();
    root["components"] = closed_components(doc);
    let validator = jsonschema::draft202012::new(&root)
        .unwrap_or_else(|e| panic!("the document's schema {schema} does not compile: {e}"));
    validator
        .iter_errors(value)
        .map(|e| format!("{}: {e}", e.instance_path()))
        .collect()
}

/// An answer of the server.
struct Reply {
    status: StatusCode,
    media_type: String,
    body: Bytes,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

/// Checks an answer to `method path`, with `path` as the document writes
/// it: the document lists its status for that operation, and its body has
/// a media type that response lists, with a JSON body its schema allows.
fn conforms(doc: &Value, method: &Method, path: &str, reply: &Reply) {
    let operation = &doc["paths"][path][method.as_str().to_lowercase()];
    assert!(operation.is_object(), "the document has no {method} {path}");
    let response = &operation["responses"][reply.status.as_str()];
    assert!(
        response.is_object(),
        "{method} {path} answered {}, which the document does not list",
        reply.status
    );
    if reply.body.is_empty() {
        return;
    }
    let content = &response["content"][&reply.media_type];
    assert!(
        content.is_object(),
        "{method} {path} answered {} with {}, which the document does not list",
        reply.status,
        reply.media_type
    );
    if reply.media_type == "application/json" {
        let errors = errors(doc, &content["schema"], &reply.json());
        assert!(
            errors.is_empty(),
            "the body of {method} {path} ({}) does not match the document: {errors:#?}\n{}",
            reply.status,
            reply.json()
        );
    }
}

#[test]
fn the_check_refuses_a_body_the_document_does_not_describe() {
    let doc = document();
    let me = json!({"$ref": "#/components/schemas/Me"});
    let good = json!({"name": "Alice", "username": "alice", "groups": [], "platform": true, "version": "1.4.0"});
    assert_eq!(errors(&doc, &me, &good), Vec::<String>::new());
    assert!(!errors(&doc, &me, &json!({"name": "Alice", "username": "alice"})).is_empty());
    let mut extra = good.clone();
    extra["nickname"] = json!("Al");
    assert!(!errors(&doc, &me, &extra).is_empty());

    let update = json!({"$ref": "#/components/schemas/Update"});
    let catalog = json!({"type": "catalog", "catalog": {"templates": []}});
    assert_eq!(errors(&doc, &update, &catalog), Vec::<String>::new());
    let mut unknown = catalog.clone();
    unknown["type"] = json!("instances");
    assert!(!errors(&doc, &update, &unknown).is_empty());
    let mut extra = catalog;
    extra["extra"] = json!(1);
    assert!(!errors(&doc, &update, &extra).is_empty());
}

// --- A stand-in cluster and the UI on it --------------------------------------

/// What the stand-in for the API server and the identity provider holds.
struct Cluster {
    url: String,
    /// The answers to GETs, by path: a status and a body.
    objects: BTreeMap<&'static str, (u16, Value)>,
    /// The access reviews asked: user, verb, resource and namespace.
    reviews: std::sync::Mutex<Vec<[String; 4]>>,
    /// The writes of a canvas layout sent: method and path.
    layout_writes: std::sync::Mutex<Vec<String>>,
}

fn list(items: Vec<Value>) -> (u16, Value) {
    (
        200,
        json!({"apiVersion": "v1", "kind": "List", "metadata": {"resourceVersion": "1"}, "items": items}),
    )
}

fn failure(code: u16, reason: &str, message: &str) -> (u16, Value) {
    (
        code,
        json!({
            "apiVersion": "v1", "kind": "Status", "metadata": {}, "status": "Failure",
            "message": message, "reason": reason, "code": code,
        }),
    )
}

fn condition(type_: &str, status: &str, reason: &str, message: &str) -> Value {
    json!({
        "type": type_, "status": status, "reason": reason, "message": message,
        "lastTransitionTime": "2026-12-06T10:00:00Z", "observedGeneration": 1,
    })
}

/// A template, which can be shared, whose kind is generated but whose
/// required CRD is missing; a generated kind whose template is gone;
/// an instance of the template in `billing`; instances of both in `shop`,
/// one with outputs, a dependency, a grant, a
/// claim, and the Deployment, Service and Ingress it rendered with the
/// Ingress's Certificate, and one the controller has not reported on; and
/// Secrets.
fn objects() -> BTreeMap<&'static str, (u16, Value)> {
    let template = json!({
        "apiVersion": "appbahn.cloud/v1alpha1", "kind": "ResourceTemplate",
        "metadata": {"name": "store", "generation": 1, "resourceVersion": "1", "uid": "t1",
                     "managedFields": [{"manager": "kubectl"}]},
        "spec": {
            "crd": {"group": "templates.example.com", "kind": "Store", "plural": "stores", "version": "v1"},
            "templateVersion": "1.2.0",
            "requiredCRDs": [{"apiVersion": "postgresql.cnpg.io/v1", "kind": "Cluster"}],
            "installHint": "helm install cnpg cnpg/cloudnative-pg",
            "tenancy": {"contract": "store/v1"},
            "parameters": {"type": "object", "properties": {
                "storageClass": {"type": "string"}, "secret": {"type": "string"},
                "next": {"type": "string"},
            }},
            "ui": {"widgets": {
                "storageClass": {"type": "clusterPicker", "kind": "StorageClass"},
                "secret": {"type": "clusterPicker", "kind": "Secret"},
                "next": {"type": "clusterPicker", "kind": "Store"},
            }},
        },
        "status": {"conditions": [
            condition("Accepted", "True", "Accepted", "generated the CRD stores.templates.example.com"),
            condition("RequirementsMet", "False", "MissingRequirement", "the CRD of Cluster (postgresql.cnpg.io/v1) is not installed"),
        ]},
    });
    let orphan = json!({
        "apiVersion": "apiextensions.k8s.io/v1", "kind": "CustomResourceDefinition",
        "metadata": {
            "name": "caches.templates.example.com", "resourceVersion": "1", "uid": "c1",
            "labels": {"app.kubernetes.io/managed-by": "appbahn", "appbahn.cloud/template": "cache"},
            "annotations": {"appbahn.cloud/generated-from": "{\"version\":\"v1\",\"kind\":\"Cache\"}"},
        },
    });
    let ready = json!({
        "apiVersion": "templates.example.com/v1", "kind": "Store",
        "metadata": {"name": "shop-db", "namespace": "shop", "generation": 1, "resourceVersion": "1",
                     "uid": "i1", "creationTimestamp": "2026-12-06T10:00:00Z"},
        "spec": {},
        "status": {
            "observedGeneration": 1, "template": "store", "templateVersion": "1.2.0",
            "bindingSecret": "shop-db-binding",
            "conditions": [
                condition("Rendered", "True", "Rendered", "applied 2 objects"),
                condition("Ready", "True", "Ready", ""),
            ],
            "objects": [
                {"apiVersion": "v1", "kind": "ConfigMap", "name": "shop-db-a", "manifest": "config", "key": "a"},
                {"apiVersion": "v1", "kind": "Service", "name": "shop-db", "manifest": "service"},
                {"apiVersion": "apps/v1", "kind": "Deployment", "name": "shop-db", "manifest": "app"},
                {"apiVersion": "networking.k8s.io/v1", "kind": "Ingress", "name": "shop-db-shop.example.com", "manifest": "domains", "key": "shop.example.com"},
            ],
            "outputs": [
                {"name": "host", "secret": false, "value": "shop-db.shop"},
                {"name": "password", "secret": true},
            ],
            "dependencies": [
                {"slot": "next", "kind": "Store", "name": "shop-new", "ready": false},
            ],
        },
    });
    let grant = json!({
        "apiVersion": "appbahn.cloud/v1alpha1", "kind": "ResourceGrant",
        "metadata": {"name": "shop-db-to-billing", "namespace": "shop", "resourceVersion": "1", "uid": "g1"},
        "spec": {"resource": {"kind": "Store", "name": "shop-db"}, "to": [{"namespace": "billing"}]},
    });
    let claim = json!({
        "apiVersion": "appbahn.cloud/v1alpha1", "kind": "ResourceClaim",
        "metadata": {"name": "billing-api-db", "namespace": "shop", "resourceVersion": "1", "uid": "r1"},
        "spec": {
            "resource": {"kind": "Store", "name": "shop-db"},
            "consumer": {"namespace": "billing", "kind": "WebApp", "name": "api", "slot": "db", "bindingSecret": "api-db"},
        },
        "status": {"conditions": [condition("Ready", "False", "Waiting", "the tenant is not ready")]},
    });
    let deployment = json!({
        "apiVersion": "apps/v1", "kind": "Deployment",
        "metadata": {"name": "shop-db", "namespace": "shop", "resourceVersion": "1", "uid": "d1",
                     "labels": {"app.kubernetes.io/managed-by": "appbahn", "appbahn.cloud/template": "store"}},
        "spec": {"replicas": 2, "selector": {}, "template": {"spec": {"containers": [
            {"name": "store", "image": "ghcr.io/acme/store@sha256:1"}]}}},
        "status": {"replicas": 2, "updatedReplicas": 2, "readyReplicas": 1},
    });
    let labels =
        json!({"app.kubernetes.io/managed-by": "appbahn", "appbahn.cloud/template": "store"});
    let service = json!({
        "apiVersion": "v1", "kind": "Service",
        "metadata": {"name": "shop-db", "namespace": "shop", "resourceVersion": "1", "uid": "s1", "labels": labels},
        "spec": {"ports": [{"port": 5432}]},
    });
    let ingress = json!({
        "apiVersion": "networking.k8s.io/v1", "kind": "Ingress",
        "metadata": {"name": "shop-db-shop.example.com", "namespace": "shop", "resourceVersion": "1", "uid": "n1",
                     "labels": labels, "annotations": {"cert-manager.io/cluster-issuer": "domains"}},
        "spec": {"rules": [{"host": "shop.example.com"}], "tls": [{"hosts": ["shop.example.com"]}]},
    });
    let certificate = json!({
        "apiVersion": "cert-manager.io/v1", "kind": "Certificate",
        "metadata": {"name": "shop-db-shop.example.com-tls", "namespace": "shop", "resourceVersion": "1", "uid": "x1",
                     "ownerReferences": [{"apiVersion": "networking.k8s.io/v1", "kind": "Ingress",
                                          "name": "shop-db-shop.example.com", "uid": "n1"}]},
        "spec": {"dnsNames": ["shop.example.com"], "secretName": "shop-db-shop.example.com-tls"},
        "status": {"conditions": [condition("Ready", "True", "Ready", "Certificate is up to date and has not expired")]},
    });
    let fresh = json!({
        "apiVersion": "templates.example.com/v1", "kind": "Store",
        "metadata": {"name": "shop-new", "namespace": "shop", "generation": 1, "resourceVersion": "1",
                     "uid": "i2", "creationTimestamp": "2026-12-06T11:00:00Z"},
        "spec": {},
    });
    let billing = json!({
        "apiVersion": "templates.example.com/v1", "kind": "Store",
        "metadata": {"name": "billing-db", "namespace": "billing", "generation": 1, "resourceVersion": "1",
                     "uid": "i4", "creationTimestamp": "2026-12-06T08:00:00Z"},
        "spec": {},
    });
    let cache = json!({
        "apiVersion": "templates.example.com/v1", "kind": "Cache",
        "metadata": {"name": "shop-cache", "namespace": "shop", "generation": 1, "resourceVersion": "1",
                     "uid": "i3", "creationTimestamp": "2026-12-06T09:00:00Z"},
        "spec": {},
    });
    let namespace = |name: &str| json!({"apiVersion": "v1", "kind": "Namespace", "metadata": {"name": name, "resourceVersion": "1"}});
    let project = |name: &str, environments: Value, status: Value| {
        json!({
            "apiVersion": "appbahn.cloud/v1alpha1", "kind": "Project",
            "metadata": {"name": name, "resourceVersion": "1", "uid": format!("p-{name}"), "generation": 1},
            "spec": {"owners": ["checkout"], "environments": environments},
            "status": status,
        })
    };
    let shop = project(
        "shop",
        json!([
            {"name": "dev", "targets": [{"namespace": "shop-dev"}]},
            {"name": "prod", "targets": [{"namespace": "shop-prod"}]},
        ]),
        json!({
            "observedGeneration": 1,
            "environments": [
                {"name": "dev", "namespace": "shop-dev", "ready": true},
                {"name": "prod", "namespace": "shop-prod", "ready": true},
            ],
            "orphaned": [{"namespace": "shop-staging", "environment": "staging"}],
        }),
    );
    let books = project(
        "books",
        json!([{"name": "dev", "targets": [{"namespace": "books-dev"}]}]),
        json!({}),
    );
    BTreeMap::from([
        (
            "/apis/appbahn.cloud/v1alpha1/projects",
            list(vec![shop, books]),
        ),
        ("/api/v1/persistentvolumes", list(vec![])),
        (
            "/api/v1/configmaps",
            list(vec![json!({
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "appbahn-canvas-layout", "namespace": "billing", "resourceVersion": "1"},
                "data": {},
            })]),
        ),
        (
            "/apis/appbahn.cloud/v1alpha1/resourcetemplates",
            list(vec![template.clone()]),
        ),
        (
            "/apis/appbahn.cloud/v1alpha1/resourcetemplates/store",
            (200, template),
        ),
        (
            "/apis/appbahn.cloud/v1alpha1/resourcetemplates/hidden",
            failure(
                403,
                "Forbidden",
                "resourcetemplates \"hidden\" is forbidden",
            ),
        ),
        (
            "/api/v1/namespaces",
            list(vec![namespace("default"), namespace("shop")]),
        ),
        (
            "/apis/apiextensions.k8s.io/v1/customresourcedefinitions",
            list(vec![orphan]),
        ),
        (
            "/apis/templates.example.com/v1/stores",
            list(vec![ready, fresh, billing]),
        ),
        ("/apis/templates.example.com/v1/caches", list(vec![cache])),
        (
            "/apis/appbahn.cloud/v1alpha1/resourcegrants",
            list(vec![grant]),
        ),
        (
            "/apis/appbahn.cloud/v1alpha1/resourceclaims",
            list(vec![claim]),
        ),
        ("/apis/apps/v1/deployments", list(vec![deployment])),
        ("/apis/apps/v1/statefulsets", list(vec![])),
        ("/apis/apps/v1/daemonsets", list(vec![])),
        ("/apis/batch/v1/jobs", list(vec![])),
        ("/apis/batch/v1/cronjobs", list(vec![])),
        ("/apis/networking.k8s.io/v1/ingresses", list(vec![ingress])),
        ("/api/v1/services", list(vec![service])),
        ("/api/v1/persistentvolumeclaims", list(vec![])),
        ("/api/v1/pods", list(vec![])),
        ("/apis/apps/v1/replicasets", list(vec![])),
        (
            "/api/v1/events",
            list(vec![json!({
                "apiVersion": "v1", "kind": "Event",
                "metadata": {"name": "shop-db.1", "namespace": "shop", "resourceVersion": "1", "uid": "e1"},
                "involvedObject": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "shop-db", "uid": "d1"},
                "type": "Normal", "reason": "ScalingReplicaSet", "message": "Scaled up replica set shop-db-1 to 2",
                "count": 1, "lastTimestamp": "2026-12-06T10:00:00Z",
            })]),
        ),
        (
            "/apis/cert-manager.io/v1/certificates",
            list(vec![certificate]),
        ),
        (
            "/apis/storage.k8s.io/v1/storageclasses",
            list(vec![
                json!({"apiVersion": "storage.k8s.io/v1", "kind": "StorageClass", "metadata": {"name": "standard"}, "provisioner": "x"}),
                json!({"apiVersion": "storage.k8s.io/v1", "kind": "StorageClass", "metadata": {"name": "fast"}, "provisioner": "x"}),
            ]),
        ),
        (
            "/api/v1/namespaces/shop/secrets",
            list(vec![
                json!({"apiVersion": "v1", "kind": "Secret", "metadata": {"name": "shop-db-binding"}}),
            ]),
        ),
        (
            "/api/v1/namespaces/shop/secrets/shop-db-binding",
            (
                200,
                json!({
                    "apiVersion": "v1", "kind": "Secret",
                    "metadata": {"name": "shop-db-binding", "namespace": "shop"},
                    "data": {"password": "aHVudGVyMg=="},
                }),
            ),
        ),
        (
            "/api/v1/namespaces/shop/pods/shop-db-1/log",
            (200, json!("starting\nready\n")),
        ),
        (
            "/api/v1/namespaces/shop/pods/hidden/log",
            failure(403, "Forbidden", "pods \"hidden\" is forbidden"),
        ),
        (
            "/api/v1/namespaces/shop/secrets/hidden",
            failure(403, "Forbidden", "secrets \"hidden\" is forbidden"),
        ),
        // Discovery of the core group and `apps`, and a Deployment AppBahn
        // applied, for one object's manifest.
        (
            "/api",
            (
                200,
                json!({"kind": "APIVersions", "versions": ["v1"], "serverAddressByClientCIDRs": []}),
            ),
        ),
        (
            "/api/v1",
            (
                200,
                json!({"kind": "APIResourceList", "groupVersion": "v1", "resources": [
                    {"name": "secrets", "singularName": "secret", "namespaced": true, "kind": "Secret", "verbs": ["get", "list"]},
                    {"name": "pods", "singularName": "pod", "namespaced": true, "kind": "Pod", "verbs": ["get", "list"]},
                ]}),
            ),
        ),
        (
            "/apis",
            (
                200,
                json!({"kind": "APIGroupList", "apiVersion": "v1", "groups": [{
                    "name": "apps",
                    "versions": [{"groupVersion": "apps/v1", "version": "v1"}],
                    "preferredVersion": {"groupVersion": "apps/v1", "version": "v1"},
                }]}),
            ),
        ),
        (
            "/apis/apps/v1",
            (
                200,
                json!({"kind": "APIResourceList", "groupVersion": "apps/v1", "resources": [
                    {"name": "deployments", "singularName": "deployment", "namespaced": true, "kind": "Deployment", "verbs": ["get", "list"]},
                ]}),
            ),
        ),
        (
            "/apis/apps/v1/namespaces/shop/deployments/shop-db",
            (
                200,
                json!({
                    "apiVersion": "apps/v1", "kind": "Deployment",
                    "metadata": {
                        "name": "shop-db", "namespace": "shop",
                        "annotations": {"appbahn.cloud/manifest": "store"},
                        "managedFields": [{
                            "manager": "appbahn", "operation": "Apply", "apiVersion": "apps/v1",
                            "fieldsType": "FieldsV1", "fieldsV1": {"f:spec": {"f:replicas": {}}},
                        }],
                    },
                    "spec": {"replicas": 2, "paused": false},
                }),
            ),
        ),
        (
            "/apis/apps/v1/namespaces/shop/deployments/hidden",
            failure(403, "Forbidden", "deployments.apps \"hidden\" is forbidden"),
        ),
    ])
}

/// The panel of the instance `shop-db`.
const PANEL: &str = "/api/panel?namespace=shop&kind=stores.templates.example.com&name=shop-db";

/// The stand-in: lists and gets from `objects`, holds every watch open,
/// allows alice everything, carol all but listing claims and Deployments,
/// dave only listing stores in `shop`, erin listing templates and stores in
/// `shop` only, gina all carol may but patching ConfigMaps, and bob
/// nothing, records the reviews and the writes of a canvas layout, and
/// serves the identity provider's discovery document. Only `billing` holds
/// a canvas layout; creating one in `shop` conflicts when a position in it
/// has the x 409, as when someone else just created it.
async fn cluster(
    State(cluster): State<Arc<Cluster>>,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> Response {
    let json = |code: u16, body: Value| {
        (
            StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            axum::Json(body),
        )
            .into_response()
    };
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
    match (method, uri.path()) {
        (Method::GET, "/.well-known/openid-configuration") => json(
            200,
            json!({
                "issuer": cluster.url,
                "authorization_endpoint": format!("{}/authorize", cluster.url),
                "token_endpoint": format!("{}/token", cluster.url),
                "jwks_uri": format!("{}/keys", cluster.url),
            }),
        ),
        (Method::POST, "/apis/authorization.k8s.io/v1/subjectaccessreviews") => {
            let mut review: Value = serde_json::from_slice(&body).unwrap_or_default();
            // Carol may do all alice may but list claims and Deployments.
            let attributes = &review["spec"]["resourceAttributes"];
            let resource = &attributes["resource"];
            let withheld = resource == "resourceclaims" || resource == "deployments";
            let user = &review["spec"]["user"];
            // Dave may list stores in shop, and nothing else.
            let dave = user == "dave"
                && attributes["verb"] == "list"
                && resource == "stores"
                && attributes["namespace"] == "shop";
            // Erin may list templates, and stores in shop.
            let erin = user == "erin"
                && attributes["verb"] == "list"
                && ((resource == "resourcetemplates"
                    && attributes["namespace"]
                        .as_str()
                        .unwrap_or_default()
                        .is_empty())
                    || (resource == "stores" && attributes["namespace"] == "shop"));
            // Frank may get the project shop, and nothing else.
            let frank = user == "frank"
                && attributes["verb"] == "get"
                && resource == "projects"
                && attributes["name"] == "shop";
            // Gina may do all carol may but patch ConfigMaps.
            let gina = user == "gina"
                && !withheld
                && !(attributes["verb"] == "patch" && resource == "configmaps");
            let allowed =
                user == "alice" || (user == "carol" && !withheld) || dave || erin || frank || gina;
            let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
            cluster.reviews.lock().expect("the reviews").push([
                text(user),
                text(&attributes["verb"]),
                text(resource),
                text(&attributes["namespace"]),
            ]);
            review["status"] = json!({"allowed": allowed});
            json(201, review)
        }
        (Method::POST, "/apis/templates.example.com/v1/namespaces/shop/stores") => {
            let object: Value = serde_json::from_slice(&body).unwrap_or_default();
            if object["metadata"]["name"] == "shop-db" {
                let (code, body) = failure(
                    409,
                    "AlreadyExists",
                    "stores.templates.example.com \"shop-db\" already exists",
                );
                return json(code, body);
            }
            if object["spec"]["size"] == "huge" {
                let (code, mut body) = failure(
                    422,
                    "Invalid",
                    "Store.templates.example.com \"big\" is invalid: spec.size: Unsupported value: \"huge\"",
                );
                body["details"] = json!({"name": "big", "kind": "Store", "causes": [
                    {"reason": "FieldValueNotSupported", "message": "Unsupported value: \"huge\"", "field": "spec.size"},
                ]});
                return json(code, body);
            }
            json(201, object)
        }
        (Method::GET, "/apis/templates.example.com/v1/namespaces/shop/stores/shop-db") => json(
            200,
            cluster.objects["/apis/templates.example.com/v1/stores"].1["items"][0].clone(),
        ),
        (Method::PATCH, "/apis/templates.example.com/v1/namespaces/shop/stores/shop-db") => {
            let patch: Value = serde_json::from_slice(&body).unwrap_or_default();
            if patch["metadata"]["resourceVersion"] != "1" {
                let (code, body) = failure(
                    409,
                    "Conflict",
                    "Operation cannot be fulfilled on stores.templates.example.com \"shop-db\": the object has been modified",
                );
                return json(code, body);
            }
            let mut object =
                cluster.objects["/apis/templates.example.com/v1/stores"].1["items"][0].clone();
            object["spec"] = patch["spec"].clone();
            object["metadata"]["generation"] = json!(2);
            json(200, object)
        }
        (Method::POST, path @ "/api/v1/namespaces/shop/configmaps") => {
            let object: Value = serde_json::from_slice(&body).unwrap_or_default();
            cluster
                .layout_writes
                .lock()
                .expect("the writes")
                .push(format!("POST {path}"));
            let taken = object["data"].as_object().is_some_and(|d| {
                d.values()
                    .any(|v| v.as_str().is_some_and(|v| v.starts_with("409,")))
            });
            if taken {
                let (code, body) = failure(
                    409,
                    "AlreadyExists",
                    "configmaps \"appbahn-canvas-layout\" already exists",
                );
                return json(code, body);
            }
            json(201, object)
        }
        (
            Method::PATCH,
            path @ ("/api/v1/namespaces/shop/configmaps/appbahn-canvas-layout"
            | "/api/v1/namespaces/billing/configmaps/appbahn-canvas-layout"),
        ) => {
            cluster
                .layout_writes
                .lock()
                .expect("the writes")
                .push(format!("PATCH {path}"));
            json(
                200,
                json!({"apiVersion": "v1", "kind": "ConfigMap",
                       "metadata": {"name": "appbahn-canvas-layout", "resourceVersion": "2"}}),
            )
        }
        (Method::DELETE, "/api/v1/namespaces/shop-staging") => json(
            200,
            json!({"apiVersion": "v1", "kind": "Namespace",
                   "metadata": {"name": "shop-staging", "deletionTimestamp": "2026-12-06T10:00:00Z"},
                   "status": {"phase": "Terminating"}}),
        ),
        (Method::DELETE, "/apis/templates.example.com/v1/namespaces/shop/stores/shop-db") => json(
            200,
            json!({"apiVersion": "v1", "kind": "Status", "status": "Success", "metadata": {}}),
        ),
        (Method::PATCH | Method::DELETE, path)
            if path.starts_with("/apis/templates.example.com/") =>
        {
            let (code, body) = failure(404, "NotFound", &format!("{path} not found"));
            json(code, body)
        }
        (Method::GET, path) => match cluster.objects.get(path) {
            Some((code, body)) => json(*code, body.clone()),
            None => {
                let (code, body) = failure(404, "NotFound", &format!("{path} not found"));
                json(code, body)
            }
        },
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

async fn listen() -> (tokio::net::TcpListener, SocketAddr) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let addr = listener.local_addr().expect("an address");
    (listener, addr)
}

/// The UI's origin, as its config names it.
const UI_URL: &str = "http://ui.test";

/// The UI's server, on a stand-in cluster.
struct Ui {
    addr: SocketAddr,
    app: Arc<App>,
    /// The stand-in cluster.
    cluster: Arc<Cluster>,
    http: HttpClient<HttpConnector, Full<Bytes>>,
}

impl Ui {
    async fn start() -> Ui {
        let (listener, addr) = listen().await;
        let url = format!("http://{addr}");
        let stand_in = Arc::new(Cluster {
            url: url.clone(),
            objects: objects(),
            reviews: std::sync::Mutex::default(),
            layout_writes: std::sync::Mutex::default(),
        });
        let routes = axum::Router::new()
            .fallback(cluster)
            .with_state(stand_in.clone());
        tokio::spawn(async move { axum::serve(listener, routes).await });

        let mut kube = kube::Config::new(url.parse().expect("a URL"));
        // Plain HTTP needs no CA; without one, the client would load the
        // system's, which a build sandbox has none of.
        kube.root_cert = Some(Vec::new());
        let client = kube::Client::try_from(kube.clone()).expect("a client");
        let config = Config {
            listen: addr,
            url: UI_URL.into(),
            oidc: Oidc {
                issuer: url,
                client_id: "appbahn-ui".into(),
                client_secret: None,
                ca_file: None,
                scopes: vec!["openid".into()],
            },
            session_key: None,
            scripts: Vec::new(),
        };
        let app = Arc::new(App {
            provider: Provider::new(config.oidc.clone(), config.redirect_uri())
                .expect("a provider"),
            sealer: Sealer::random(),
            cache: Cache::start(client.clone()),
            reviews: Reviews::new(ClusterReviewer(client)),
            kube,
            config,
        });
        let (listener, addr) = listen().await;
        let routes = router(app.clone());
        tokio::spawn(async move { axum::serve(listener, routes).await });
        Ui {
            addr,
            app,
            cluster: stand_in,
            http: HttpClient::builder(TokioExecutor::new()).build_http(),
        }
    }

    /// The session cookie of a person signed in as `user`.
    fn cookie(&self, user: &str) -> String {
        let session = Session {
            id_token: "header.payload.signature".into(),
            name: user.to_uppercase(),
            user: User {
                username: user.into(),
                groups: vec!["system:authenticated".into()],
                ..User::default()
            },
            expires: now() + 3600,
        };
        format!(
            "{SESSION_COOKIE}={}",
            self.app.sealer.seal(SESSION_COOKIE, &session)
        )
    }

    /// `method path`, as `user` when one is given, from another origin when
    /// one is given.
    async fn send(
        &self,
        method: &Method,
        path: &str,
        user: Option<&str>,
        origin: Option<&str>,
    ) -> Reply {
        self.send_body(method, path, user, origin, None).await
    }

    /// `method path` with a JSON body, as `user`.
    async fn send_json(&self, method: &Method, path: &str, user: &str, body: &Value) -> Reply {
        self.send_body(method, path, Some(user), None, Some(body))
            .await
    }

    async fn send_body(
        &self,
        method: &Method,
        path: &str,
        user: Option<&str>,
        origin: Option<&str>,
        body: Option<&Value>,
    ) -> Reply {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("http://{}{path}", self.addr));
        if let Some(user) = user {
            request = request.header(COOKIE, self.cookie(user));
        }
        if let Some(origin) = origin {
            request = request.header(ORIGIN, origin);
        }
        let bytes = match body {
            Some(body) => {
                request = request.header(CONTENT_TYPE, "application/json");
                Bytes::from(body.to_string())
            }
            None => Bytes::new(),
        };
        let request = request.body(Full::new(bytes)).expect("a request");
        let response = self.http.request(request).await.expect("an answer");
        let status = response.status();
        let media_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .unwrap_or_default()
            .trim()
            .to_owned();
        let body = response
            .into_body()
            .collect()
            .await
            .expect("a body")
            .to_bytes();
        Reply {
            status,
            media_type,
            body,
        }
    }

    /// GETs `path` as `user` until its JSON body passes `ready`, while the
    /// cache fills.
    async fn get_until(&self, path: &str, user: &str, ready: impl Fn(&Value) -> bool) -> Reply {
        for _ in 0..200 {
            let reply = self.send(&Method::GET, path, Some(user), None).await;
            if ready(&reply.json()) {
                return reply;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("GET {path} never gave what the test waits for");
    }
}

// --- The tests ----------------------------------------------------------------------

/// The paths the server routes, from its `Debug` output: axum lists its
/// routes nowhere else.
fn served_paths(router: &axum::Router) -> BTreeSet<String> {
    let text = format!("{router:?}");
    let mut paths = BTreeSet::new();
    for prefix in ["\"/api/", "\"/auth/"] {
        for (at, _) in text.match_indices(prefix) {
            let rest = &text[at + 1..];
            if let Some(end) = rest.find('"') {
                paths.insert(rest[..end].to_owned());
            }
        }
    }
    paths
}

#[tokio::test]
async fn the_document_describes_every_route_under_api_and_auth() {
    let doc = document();
    let ui = Ui::start().await;
    let documented: BTreeSet<String> = doc["paths"]
        .as_object()
        .expect("paths")
        .keys()
        .cloned()
        .collect();
    let served = served_paths(&router(ui.app.clone()));
    assert!(served.contains("/api/me"), "no routes found in {served:?}");
    assert_eq!(served, documented);

    // Each path answers the methods the document lists and refuses the
    // others, with a status the document lists.
    for path in &documented {
        let concrete = path.replace("{name}", "store");
        for method in [
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ] {
            let reply = ui.send(&method, &concrete, None, None).await;
            let listed = doc["paths"][path][method.as_str().to_lowercase()].is_object();
            if listed {
                conforms(&doc, &method, path, &reply);
            } else {
                assert_eq!(
                    reply.status,
                    StatusCode::METHOD_NOT_ALLOWED,
                    "{method} {path} is served but not in the document"
                );
            }
        }
    }
    let unknown = ui.send(&Method::GET, "/api/unknown", None, None).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn me_says_whether_the_person_may_create_templates() {
    let ui = Ui::start().await;
    let get = Method::GET;
    for (user, platform) in [("alice", true), ("bob", false)] {
        let reply = ui.send(&get, "/api/me", Some(user), None).await;
        assert_eq!(reply.status, StatusCode::OK, "{user}");
        assert_eq!(reply.json()["platform"], platform, "{user}");
    }
    let asked: Vec<String> = ui
        .cluster
        .reviews
        .lock()
        .expect("the reviews")
        .iter()
        .map(|[user, verb, resource, _]| format!("{user} {verb} {resource}"))
        .collect();
    assert!(
        asked.contains(&"alice create resourcetemplates".to_owned()),
        "a review of creating templates: {asked:?}"
    );
}

#[tokio::test]
async fn me_says_the_version_the_binary_was_built_as() {
    // A build that names a commit is that commit; one that names none, or
    // an empty one, is its release's version.
    let commit = "325007346f9f20a1479a4ba2d7a3d9ca18b9b71d";
    assert_eq!(super::auth::built(Some(commit), "1.4.0"), commit);
    assert_eq!(super::auth::built(Some(""), "1.4.0"), "1.4.0");
    assert_eq!(super::auth::built(None, "1.4.0"), "1.4.0");

    let ui = Ui::start().await;
    let reply = ui.send(&Method::GET, "/api/me", Some("alice"), None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["version"], super::auth::VERSION);
}

#[tokio::test]
async fn every_answer_of_the_api_matches_the_document() {
    let doc = document();
    let ui = Ui::start().await;
    let get = Method::GET;
    let mut checked = 0;
    let mut check = |method: &Method, path: &str, reply: Reply, expected: StatusCode| {
        assert_eq!(reply.status, expected, "{method} {path}");
        conforms(&doc, method, path, &reply);
        checked += 1;
        reply
    };

    // Signed out, signing in and out.
    let reply = ui.send(&get, "/api/me", None, None).await;
    check(&get, "/api/me", reply, StatusCode::FOUND);
    let reply = ui
        .send(&get, "/auth/login?return=/catalog", None, None)
        .await;
    check(&get, "/auth/login", reply, StatusCode::FOUND);
    for query in ["?state=s&code=c", "?error=access_denied"] {
        let reply = ui
            .send(&get, &format!("/auth/callback{query}"), None, None)
            .await;
        check(&get, "/auth/callback", reply, StatusCode::SEE_OTHER);
    }
    let post = Method::POST;
    let reply = ui.send(&post, "/auth/logout", Some("alice"), None).await;
    check(&post, "/auth/logout", reply, StatusCode::SEE_OTHER);
    let reply = ui
        .send(
            &post,
            "/auth/logout",
            Some("alice"),
            Some("http://evil.test"),
        )
        .await;
    check(&post, "/auth/logout", reply, StatusCode::FORBIDDEN);

    // Alice may see everything.
    let reply = ui.send(&get, "/api/me", Some("alice"), None).await;
    let me = check(&get, "/api/me", reply, StatusCode::OK).json();
    assert_eq!(me["username"], "alice");
    assert_eq!(me["platform"], true);
    let reply = ui
        .get_until("/api/catalog", "alice", |c| c["orphans"][0].is_object())
        .await;
    let catalog = check(&get, "/api/catalog", reply, StatusCode::OK).json();
    assert_eq!(catalog["templates"][0]["requirements"], "missing");
    assert!(
        catalog["templates"][0]["instances"].is_u64(),
        "each template says how many instances it has"
    );
    let reply = ui
        .get_until("/api/instances?namespace=shop", "alice", |i| {
            i["instances"].as_array().is_some_and(|i| i.len() == 3)
                && i["instances"][1]["grants"][0].is_object()
                && i["instances"][1]["claims"][0].is_object()
                && i["instances"][1]["workloads"][0]["health"] == "healthy"
                && i["instances"][1]["workloads"][1]["health"] == "progressing"
                && i["instances"][1]["workloads"][2]["facts"][0]["state"].is_object()
        })
        .await;
    let instances = check(&get, "/api/instances", reply, StatusCode::OK).json();
    let db = &instances["instances"][1];
    assert_eq!(db["reveal"]["allowed"], true);
    assert_eq!(db["edit"]["allowed"], true);
    assert_eq!(
        db["delete"]["permission"],
        "delete stores.templates.example.com in shop"
    );
    assert_eq!(db["dependencies"][0]["crd"], "stores.templates.example.com");
    assert_eq!(db["dependencies"][0]["readable"], true);
    assert_eq!(db["grants"][0]["namespaces"], json!(["billing"]));
    assert_eq!(db["claims"][0]["ready"], false);
    assert_eq!(db["workloads"][0]["facts"][1]["value"], "5432/TCP");
    assert_eq!(db["workloads"][1]["facts"][1]["value"], "1 of 2 ready");
    assert_eq!(
        db["workloads"][2]["facts"][0]["state"]["text"],
        "Certificate issued"
    );
    assert_eq!(instances["instances"][2]["observedGeneration"], Value::Null);
    for query in ["", "?namespace=Not_A_Namespace"] {
        let reply = ui
            .send(&get, &format!("/api/instances{query}"), Some("alice"), None)
            .await;
        check(&get, "/api/instances", reply, StatusCode::BAD_REQUEST);
    }

    // Alice sees the instance's tree and events.
    let reply = ui
        .get_until(PANEL, "alice", |p| {
            p["objects"][2]["health"] == "progressing" && p["events"][0].is_object()
        })
        .await;
    let panel = check(&get, "/api/panel", reply, StatusCode::OK).json();
    let rows: Vec<(&Value, &Value, &Value)> = panel["objects"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| (&o["kind"], &o["name"], &o["health"]))
        .collect();
    assert_eq!(
        rows,
        [
            (&json!("ConfigMap"), &json!("shop-db-a"), &Value::Null),
            (&json!("Service"), &json!("shop-db"), &json!("healthy")),
            (
                &json!("Deployment"),
                &json!("shop-db"),
                &json!("progressing")
            ),
            (
                &json!("Ingress"),
                &json!("shop-db-shop.example.com"),
                &Value::Null
            ),
        ]
    );
    assert_eq!(panel["objects"][0]["key"], "a");
    assert_eq!(panel["events"][0]["reason"], "ScalingReplicaSet");
    for query in [
        "?namespace=shop&kind=stores.templates.example.com",
        "?namespace=Shop&kind=k&name=n",
    ] {
        let reply = ui
            .send(&get, &format!("/api/panel{query}"), Some("alice"), None)
            .await;
        check(&get, "/api/panel", reply, StatusCode::BAD_REQUEST);
    }

    // Carol sees the Deployment without its health, and the permission she
    // lacks,
    let reply = ui
        .get_until(PANEL, "carol", |p| p["denied"][0].is_string())
        .await;
    let panel = check(&get, "/api/panel", reply, StatusCode::OK).json();
    assert_eq!(panel["objects"][2]["health"], Value::Null);
    assert_eq!(panel["denied"], json!(["list deployments.apps in shop"]));

    // Carol sees the grants, and the permission she lacks for the claims,
    let reply = ui
        .get_until("/api/instances?namespace=shop", "carol", |i| {
            i["instances"][1]["grants"][0].is_object()
        })
        .await;
    let instances = check(&get, "/api/instances", reply, StatusCode::OK).json();
    let db = &instances["instances"][1];
    assert_eq!(db["claims"], json!([]));
    assert_eq!(
        db["claimsDenied"],
        "list resourceclaims.appbahn.cloud in shop"
    );
    assert!(db.get("grantsDenied").is_none(), "{db}");
    // and the workloads but the Deployment, which she may not list.
    let kinds: Vec<&Value> = db["workloads"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| &w["kind"])
        .collect();
    assert_eq!(kinds, [&json!("Service"), &json!("Ingress")]);
    assert_eq!(
        db["workloadsDenied"],
        json!(["list deployments.apps in shop"])
    );

    // Bob may see nothing.
    let reply = ui.send(&get, "/api/me", Some("bob"), None).await;
    let me = check(&get, "/api/me", reply, StatusCode::OK).json();
    assert_eq!(me["platform"], false);
    let reply = ui.send(&get, "/api/catalog", Some("bob"), None).await;
    let catalog = check(&get, "/api/catalog", reply, StatusCode::OK).json();
    assert!(catalog["denied"].is_object());
    let reply = ui.send(&get, PANEL, Some("bob"), None).await;
    check(&get, "/api/panel", reply, StatusCode::NOT_FOUND);
    let reply = ui
        .send(&get, "/api/instances?namespace=shop", Some("bob"), None)
        .await;
    let instances = check(&get, "/api/instances", reply, StatusCode::OK).json();
    assert!(instances["denied"][0].is_string());

    // What the API server answers the person.
    for (query, status) in [
        (
            "namespace=shop&name=shop-db-binding&key=password",
            StatusCode::OK,
        ),
        (
            "namespace=shop&name=shop-db-binding&key=missing",
            StatusCode::NOT_FOUND,
        ),
        (
            "namespace=shop&name=hidden&key=password",
            StatusCode::FORBIDDEN,
        ),
        (
            "namespace=Shop&name=shop-db-binding&key=password",
            StatusCode::BAD_REQUEST,
        ),
        ("namespace=shop", StatusCode::BAD_REQUEST),
    ] {
        let reply = ui
            .send(&get, &format!("/api/secret?{query}"), Some("alice"), None)
            .await;
        check(&get, "/api/secret", reply, status);
    }
    for (query, status) in [
        (
            "namespace=shop&pod=shop-db-1&container=store",
            StatusCode::OK,
        ),
        (
            "namespace=shop&pod=hidden&follow=true",
            StatusCode::FORBIDDEN,
        ),
        ("namespace=shop&pod=missing", StatusCode::NOT_FOUND),
        ("namespace=shop", StatusCode::BAD_REQUEST),
    ] {
        let reply = ui
            .send(&get, &format!("/api/logs?{query}"), Some("alice"), None)
            .await;
        let reply = check(&get, "/api/logs", reply, status);
        if status == StatusCode::OK {
            assert!(
                String::from_utf8_lossy(&reply.body).contains("ready"),
                "the logs as the API server sent them"
            );
        }
    }
    for (query, status) in [
        (
            "namespace=shop&group=apps&kind=Deployment&name=shop-db",
            StatusCode::OK,
        ),
        (
            "namespace=shop&kind=Secret&name=shop-db-binding",
            StatusCode::OK,
        ),
        (
            "namespace=shop&group=apps&kind=Deployment&name=hidden",
            StatusCode::FORBIDDEN,
        ),
        (
            "namespace=shop&group=apps&kind=Gadget&name=shop-db",
            StatusCode::NOT_FOUND,
        ),
        (
            "namespace=shop&group=nowhere.example.com&kind=Gadget&name=x",
            StatusCode::NOT_FOUND,
        ),
        ("namespace=shop&kind=Secret", StatusCode::BAD_REQUEST),
    ] {
        let reply = ui
            .send(&get, &format!("/api/object?{query}"), Some("alice"), None)
            .await;
        let reply = check(&get, "/api/object", reply, status);
        if query.contains("shop-db-binding") {
            let text = String::from_utf8_lossy(&reply.body).into_owned();
            assert!(!text.contains("aHVudGVyMg"), "a Secret's value: {text}");
            assert_eq!(reply.json()["live"]["data"]["password"], "••••");
        } else if status == StatusCode::OK {
            let object = reply.json();
            assert_eq!(object["applied"]["spec"], json!({"replicas": 2}));
            assert_eq!(object["live"]["spec"]["paused"], false);
            assert!(object["live"]["metadata"].get("managedFields").is_none());
        }
    }
    let reply = ui
        .get_until("/api/search", "alice", |s| {
            s["instances"].as_array().is_some_and(|i| i.len() == 4)
        })
        .await;
    let search = check(&get, "/api/search", reply, StatusCode::OK).json();
    assert_eq!(search["templates"][0]["name"], "store");
    for (name, status) in [
        ("store", StatusCode::OK),
        ("hidden", StatusCode::FORBIDDEN),
        ("missing", StatusCode::NOT_FOUND),
    ] {
        let path = format!("/api/templates/{name}/manifest");
        let reply = ui.send(&get, &path, Some("alice"), None).await;
        check(&get, "/api/templates/{name}/manifest", reply, status);
    }

    // The form of a template, and creating an instance as the person.
    for (path, user, status) in [
        (
            "/api/templates/store/form?namespace=shop",
            "alice",
            StatusCode::OK,
        ),
        (
            "/api/templates/store/form?namespace=Shop",
            "alice",
            StatusCode::BAD_REQUEST,
        ),
        (
            "/api/templates/missing/form?namespace=shop",
            "alice",
            StatusCode::NOT_FOUND,
        ),
        (
            "/api/templates/store/form?namespace=shop",
            "bob",
            StatusCode::FORBIDDEN,
        ),
    ] {
        let reply = ui.send(&get, path, Some(user), None).await;
        let reply = check(&get, "/api/templates/{name}/form", reply, status);
        if status == StatusCode::OK {
            let form = reply.json();
            assert_eq!(form["apiVersion"], "templates.example.com/v1");
            assert_eq!(form["create"]["allowed"], true);
            assert_eq!(
                form["choices"],
                json!({
                    "storageClass": {"names": ["fast", "standard"]},
                    "secret": {"names": ["shop-db-binding"]},
                    "next": {"names": ["shop-db", "shop-new"]},
                })
            );
        }
    }
    let store = |name: &str, spec: Value| {
        json!({
            "apiVersion": "templates.example.com/v1", "kind": "Store",
            "metadata": {"name": name, "namespace": "shop"}, "spec": spec,
        })
    };
    let path = "/api/instances";
    for (object, status) in [
        (store("big", json!({"size": "small"})), StatusCode::CREATED),
        (
            store("big", json!({"size": "huge"})),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (store("shop-db", json!({})), StatusCode::CONFLICT),
        (
            json!({"apiVersion": "v1", "kind": "Secret", "metadata": {"name": "s", "namespace": "shop"}}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"apiVersion": "templates.example.com/v1", "kind": "Store", "metadata": {"name": "s"}}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"apiVersion": "templates.example.com/v1", "kind": "Store", "metadata": {"name": "s", "namespace": "Shop"}}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let reply = ui.send_json(&post, path, "alice", &object).await;
        let reply = check(&post, path, reply, status);
        match status {
            StatusCode::CREATED => assert_eq!(
                reply.json(),
                json!({"namespace": "shop", "crd": "stores.templates.example.com", "name": "big"})
            ),
            StatusCode::UNPROCESSABLE_ENTITY => {
                assert_eq!(reply.json()["causes"][0]["field"], "spec.size");
            }
            StatusCode::CONFLICT => {
                assert_eq!(reply.json()["causes"][0]["field"], "metadata.name");
            }
            _ => {}
        }
    }
    let reply = ui.send(&post, path, Some("alice"), None).await;
    check(&post, path, reply, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let reply = ui
        .send(&post, path, Some("alice"), Some("http://evil.test"))
        .await;
    check(&post, path, reply, StatusCode::FORBIDDEN);

    // Changing and deleting an instance as the person.
    let change = |generation: i64, spec: Value| {
        json!({
            "apiVersion": "templates.example.com/v1", "kind": "Store",
            "metadata": {"name": "shop-db", "namespace": "shop", "generation": generation},
            "spec": spec,
        })
    };
    let patch = Method::PATCH;
    for (body, status) in [
        (change(1, json!({"size": "large"})), StatusCode::OK),
        (change(0, json!({"size": "large"})), StatusCode::CONFLICT),
    ] {
        let reply = ui.send_json(&patch, path, "alice", &body).await;
        let reply = check(&patch, path, reply, status);
        if status == StatusCode::OK {
            // The generation the write left, which the changes made after
            // it are made against.
            assert_eq!(reply.json()["generation"], 2);
        }
        if status == StatusCode::CONFLICT {
            assert!(
                reply.json()["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("changed since you opened it")),
                "{}",
                reply.json()
            );
        }
    }
    let delete = Method::DELETE;
    for (query, status) in [
        (
            "namespace=shop&crd=stores.templates.example.com&name=shop-db",
            StatusCode::OK,
        ),
        (
            "namespace=shop&crd=stores.templates.example.com&name=gone",
            StatusCode::NOT_FOUND,
        ),
        (
            "namespace=shop&crd=secrets&name=shop-db",
            StatusCode::BAD_REQUEST,
        ),
        ("namespace=shop", StatusCode::BAD_REQUEST),
    ] {
        let reply = ui
            .send(&delete, &format!("{path}?{query}"), Some("alice"), None)
            .await;
        check(&delete, path, reply, status);
    }
    let reply = ui
        .get_until(
            "/api/templates/store/form?namespace=shop&instance=shop-db",
            "alice",
            |f| f["instance"].is_object(),
        )
        .await;
    let form = check(&get, "/api/templates/{name}/form", reply, StatusCode::OK).json();
    assert_eq!(form["instance"]["resourceVersion"], "1");
    assert_eq!(form["instance"]["generation"], 1);
    assert_eq!(form["instance"]["update"]["allowed"], true);
    let reply = ui
        .send(
            &get,
            "/api/templates/store/form?namespace=shop&instance=gone",
            Some("alice"),
            None,
        )
        .await;
    check(
        &get,
        "/api/templates/{name}/form",
        reply,
        StatusCode::NOT_FOUND,
    );
    assert_eq!(checked, 59);
}

#[tokio::test]
async fn every_message_of_the_websocket_matches_the_document() {
    let doc = document();
    let ui = Ui::start().await;
    ui.get_until("/api/instances?namespace=shop", "alice", |i| {
        i["instances"].as_array().is_some_and(|i| i.len() == 3)
    })
    .await;
    let get = Method::GET;

    // A handshake to /api/watch with this query, as alice when `signed_in`,
    // from `origin` when one is given: the answer to it, and the socket
    // when it opened.
    let handshake = async |query: &str, signed_in: bool, origin: Option<&str>| {
        let mut request = format!("ws://{}/api/watch{query}", ui.addr)
            .into_client_request()
            .expect("a handshake");
        let headers = request.headers_mut();
        if signed_in {
            headers.insert(COOKIE, ui.cookie("alice").parse().expect("a header"));
        }
        if let Some(origin) = origin {
            headers.insert(ORIGIN, origin.parse().expect("a header"));
        }
        let (status, socket) = match tokio_tungstenite::connect_async(request).await {
            Ok((socket, response)) => (response.status(), Some(socket)),
            Err(tungstenite::Error::Http(response)) => (response.status(), None),
            Err(e) => panic!("the handshake to /api/watch{query} failed: {e}"),
        };
        let reply = Reply {
            status,
            media_type: String::new(),
            body: Bytes::new(),
        };
        conforms(&doc, &Method::GET, "/api/watch", &reply);
        (status, socket)
    };

    // A plain GET, a namespace that is not one, another origin and no
    // session are refused.
    let reply = ui.send(&get, "/api/watch", Some("alice"), None).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    conforms(&doc, &get, "/api/watch", &reply);
    let refused = [
        (
            handshake("?namespace=Shop", true, None).await,
            StatusCode::BAD_REQUEST,
        ),
        (
            handshake("", true, Some("http://evil.test")).await,
            StatusCode::FORBIDDEN,
        ),
        (handshake("", false, None).await, StatusCode::FOUND),
    ];
    for ((status, socket), expected) in refused {
        assert_eq!(status, expected);
        assert!(socket.is_none());
    }

    // A kind and a name need a namespace, and each other.
    for query in [
        "?kind=stores.templates.example.com&name=shop-db",
        "?namespace=shop&name=shop-db",
    ] {
        let (status, socket) = handshake(query, true, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        assert!(socket.is_none());
    }

    let (status, socket) = handshake(
        "?namespace=shop&kind=stores.templates.example.com&name=shop-db",
        true,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
    let mut socket = socket.expect("the websocket opens");
    let update = json!({"$ref": "#/components/schemas/Update"});
    // Each is sent as soon as it is ready, so in no set order, and the
    // instances may come twice: the namespace's own, then all of them.
    let every = ["catalog", "instances", "panel", "projects"];
    let mut kinds = std::collections::BTreeSet::new();
    while kinds.len() < every.len() {
        let message = tokio::time::timeout(Duration::from_secs(10), socket.next())
            .await
            .expect("a message in time")
            .expect("the socket open")
            .expect("a message");
        let tungstenite::Message::Text(text) = message else {
            continue;
        };
        let message: Value = serde_json::from_str(&text).expect("JSON");
        let errors = errors(&doc, &update, &message);
        assert!(
            errors.is_empty(),
            "a message does not match the document: {errors:#?}\n{message}"
        );
        let kind = message["type"].as_str().unwrap_or_default().to_owned();
        assert!(every.contains(&kind.as_str()), "an unexpected {kind}");
        kinds.insert(kind);
    }
}

#[tokio::test]
async fn the_catalog_counts_only_the_instances_the_person_may_list() {
    let ui = Ui::start().await;
    let counts = |catalog: &Value| {
        (
            catalog["templates"][0]["instances"].as_u64(),
            catalog["orphans"][0]["instances"].as_u64(),
        )
    };
    // Alice may list everything: the three stores, in billing and shop, and
    // the cache of the orphaned kind.
    let alice = ui
        .get_until("/api/catalog", "alice", |c| {
            c["templates"][0]["instances"] == 3 && c["orphans"][0].is_object()
        })
        .await
        .json();
    assert_eq!(counts(&alice), (Some(3), Some(1)));
    // Erin may list the templates but only the stores of shop: billing's
    // store stays uncounted. The orphaned kind still counts its cache, which
    // no one may list once its template is gone.
    let reply = ui
        .send(&Method::GET, "/api/catalog", Some("erin"), None)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(counts(&reply.json()), (Some(2), Some(1)));
}

#[tokio::test]
async fn the_search_offers_the_templates_and_instances_the_person_may_list() {
    let ui = Ui::start().await;
    let found = |search: &Value| -> Vec<String> {
        search["instances"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|i| {
                format!(
                    "{}/{}/{} {}",
                    i["namespace"].as_str().unwrap_or_default(),
                    i["kind"].as_str().unwrap_or_default(),
                    i["name"].as_str().unwrap_or_default(),
                    i["state"].as_str().unwrap_or_default()
                )
            })
            .collect()
    };
    // Alice may list everything: every template and every instance, of
    // both kinds, in both namespaces, from one cluster-wide review per kind.
    let alice = ui
        .get_until("/api/search", "alice", |s| {
            s["instances"].as_array().is_some_and(|i| i.len() == 4)
        })
        .await
        .json();
    assert_eq!(
        alice["templates"],
        json!([{"name": "store", "kind": "Store", "group": "templates.example.com"}])
    );
    assert!(alice.get("templatesDenied").is_none(), "{alice}");
    assert_eq!(
        found(&alice),
        [
            "billing/Store/billing-db pending",
            "shop/Cache/shop-cache pending",
            "shop/Store/shop-db ready",
            "shop/Store/shop-new pending",
        ]
    );
    let asked = |user: &str| -> Vec<String> {
        ui.cluster
            .reviews
            .lock()
            .expect("the reviews")
            .iter()
            .filter(|[u, verb, resource, _]| {
                u == user && verb == "list" && (resource == "stores" || resource == "caches")
            })
            .map(|[_, _, resource, namespace]| format!("{resource} in {namespace}"))
            .collect()
    };
    let mut alice_asked = asked("alice");
    alice_asked.sort();
    alice_asked.dedup();
    assert_eq!(alice_asked, ["caches in ", "stores in "]);

    // Dave may list stores in shop only: no templates, with the permission
    // named, and the stores of shop, after asking per namespace.
    let reply = ui
        .send(&Method::GET, "/api/search", Some("dave"), None)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let dave = reply.json();
    assert_eq!(dave["templates"], json!([]));
    assert_eq!(
        dave["templatesDenied"],
        "list resourcetemplates.appbahn.cloud"
    );
    assert_eq!(
        found(&dave),
        ["shop/Store/shop-db ready", "shop/Store/shop-new pending"]
    );
    let mut dave_asked = asked("dave");
    dave_asked.sort();
    assert_eq!(
        dave_asked,
        [
            "caches in ",
            "caches in shop",
            "stores in ",
            "stores in billing",
            "stores in shop",
        ]
    );
    // A second search reuses every answer.
    let before = ui.cluster.reviews.lock().expect("the reviews").len();
    ui.send(&Method::GET, "/api/search", Some("dave"), None)
        .await;
    assert_eq!(
        ui.cluster.reviews.lock().expect("the reviews").len(),
        before
    );

    // Bob may list nothing.
    let bob = ui
        .send(&Method::GET, "/api/search", Some("bob"), None)
        .await
        .json();
    assert_eq!(bob["templates"], json!([]));
    assert!(bob["templatesDenied"].is_string());
    assert_eq!(bob["instances"], json!([]));
}

#[tokio::test]
async fn the_projects_are_those_the_person_may_read() {
    let doc = document();
    let ui = Ui::start().await;
    let get = Method::GET;
    let names = |projects: &Value| -> Vec<String> {
        projects["projects"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| p["name"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    // Alice may list projects: both, by name, each with its environments
    // in order and what it orphaned, which she may delete.
    let reply = ui
        .get_until("/api/projects", "alice", |p| names(p).len() == 2)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    conforms(&doc, &get, "/api/projects", &reply);
    let alice = reply.json();
    assert_eq!(names(&alice), ["books", "shop"]);
    let shop = &alice["projects"][1];
    assert_eq!(
        shop["environments"],
        json!([
            {"name": "dev", "namespace": "shop-dev", "ready": true},
            {"name": "prod", "namespace": "shop-prod", "ready": true},
        ])
    );
    assert_eq!(
        shop["orphaned"],
        json!([{"name": "staging", "namespace": "shop-staging",
                "delete": {"allowed": true, "permission": "delete namespaces/shop-staging"}}])
    );
    // books has not been reported on: its environment is not ready yet.
    assert_eq!(alice["projects"][0]["environments"][0]["ready"], false);

    // Frank may get shop alone: shop, after asking per project, without
    // the right to delete its orphaned namespace.
    let reply = ui.send(&get, "/api/projects", Some("frank"), None).await;
    let frank = reply.json();
    assert_eq!(names(&frank), ["shop"]);
    assert_eq!(
        frank["projects"][0]["orphaned"][0]["delete"]["allowed"],
        false
    );
    let asked: BTreeSet<String> = ui
        .cluster
        .reviews
        .lock()
        .expect("the reviews")
        .iter()
        .filter(|[user, _, resource, _]| user == "frank" && resource == "projects")
        .map(|[_, verb, _, _]| verb.clone())
        .collect();
    assert_eq!(asked, BTreeSet::from(["get".to_owned(), "list".to_owned()]));

    // Bob may read none.
    let reply = ui.send(&get, "/api/projects", Some("bob"), None).await;
    assert_eq!(reply.json(), json!({"projects": []}));
}

/// The diff of two environments of a project the person reads, at first
/// with the next environment; none for a namespace of no project they read.
#[tokio::test]
async fn the_diff_is_of_two_environments_of_a_project_the_person_reads() {
    let doc = document();
    let ui = Ui::start().await;
    let get = Method::GET;
    let path = "/api/diff";
    ui.get_until("/api/projects", "alice", |p| {
        p["projects"].as_array().is_some_and(|p| p.len() == 2)
    })
    .await;
    for query in ["?namespace=shop-dev", "?namespace=shop-prod&with=shop-dev"] {
        let reply = ui
            .send(&get, &format!("{path}{query}"), Some("alice"), None)
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{query}");
        conforms(&doc, &get, path, &reply);
        let diff = reply.json();
        assert_eq!(diff["project"], "shop");
        assert_eq!(diff["instances"], json!([]));
    }
    let reply = ui
        .send(
            &get,
            &format!("{path}?namespace=shop-dev"),
            Some("alice"),
            None,
        )
        .await;
    assert_eq!(
        (reply.json()["from"].clone(), reply.json()["with"].clone()),
        (
            json!({"environment": "dev", "namespace": "shop-dev"}),
            json!({"environment": "prod", "namespace": "shop-prod"})
        )
    );
    // A project Bob may not read, a namespace of no project, an
    // environment compared with itself, and one with no other.
    for (user, query) in [
        ("bob", "?namespace=shop-dev"),
        ("alice", "?namespace=shop"),
        ("alice", "?namespace=shop-dev&with=shop-dev"),
        ("alice", "?namespace=books-dev"),
    ] {
        let reply = ui
            .send(&get, &format!("{path}{query}"), Some(user), None)
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{user} {query}");
        conforms(&doc, &get, path, &reply);
    }
    for query in [
        "?namespace=Not_A_Namespace",
        "?namespace=shop-dev&with=No_Such",
    ] {
        let reply = ui
            .send(&get, &format!("{path}{query}"), Some("alice"), None)
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{query}");
        conforms(&doc, &get, path, &reply);
    }
}

#[tokio::test]
async fn only_an_orphaned_environment_of_a_project_the_person_reads_is_deleted() {
    let doc = document();
    let ui = Ui::start().await;
    let delete = Method::DELETE;
    let path = "/api/environments";
    ui.get_until("/api/projects", "alice", |p| {
        p["projects"].as_array().is_some_and(|p| p.len() == 2)
    })
    .await;
    // An environment the project still has, a namespace of no project, or
    // an orphaned one of a project the person may not read: refused, with
    // nothing sent to the API server.
    for (user, namespace) in [
        ("alice", "shop-prod"),
        ("alice", "elsewhere"),
        ("bob", "shop-staging"),
    ] {
        let reply = ui
            .send(
                &delete,
                &format!("{path}?namespace={namespace}"),
                Some(user),
                None,
            )
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{user} {namespace}");
        conforms(&doc, &delete, path, &reply);
    }
    for query in ["", "?namespace=Not_A_Namespace"] {
        let reply = ui
            .send(&delete, &format!("{path}{query}"), Some("alice"), None)
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{query}");
        conforms(&doc, &delete, path, &reply);
    }
    let reply = ui
        .send(
            &delete,
            &format!("{path}?namespace=shop-staging"),
            Some("alice"),
            Some("http://evil.test"),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    conforms(&doc, &delete, path, &reply);
    // The orphaned namespace of a project she reads: deleted, as her.
    let reply = ui
        .send(
            &delete,
            &format!("{path}?namespace=shop-staging"),
            Some("alice"),
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    conforms(&doc, &delete, path, &reply);
    assert_eq!(
        reply.json(),
        json!({"project": "shop", "environment": "staging", "namespace": "shop-staging"})
    );
}

#[tokio::test]
async fn a_save_creates_the_layout_where_there_is_none_and_patches_it_where_there_is_one() {
    let doc = document();
    let ui = Ui::start().await;
    let put = Method::PUT;
    let path = "/api/layout";
    // The cache holds billing's layout, and shop has none.
    let billing = ui
        .get_until("/api/instances?namespace=billing", "alice", |i| {
            i["layout"]["save"]["permission"]
                .as_str()
                .is_some_and(|p| p.starts_with("patch"))
                && i["canvas"]["nodes"]
                    .as_array()
                    .is_some_and(|n| !n.is_empty())
        })
        .await
        .json();
    let shop = ui
        .get_until("/api/instances?namespace=shop", "gina", |i| {
            i["instances"].as_array().is_some_and(|i| i.len() == 3)
        })
        .await
        .json();
    // What each is asked is what the save will do: gina, who may create
    // ConfigMaps but not patch them, may save where there is none, and
    // not where there is one.
    assert_eq!(
        shop["layout"]["save"],
        json!({"allowed": true, "permission": "create configmaps in shop"})
    );
    let gina_billing = ui
        .send(
            &Method::GET,
            "/api/instances?namespace=billing",
            Some("gina"),
            None,
        )
        .await
        .json();
    assert_eq!(
        gina_billing["layout"]["save"],
        json!({"allowed": false, "permission": "patch configmaps/appbahn-canvas-layout in billing"})
    );
    let node = |instances: &Value, name: &str| {
        instances["canvas"]["nodes"]
            .as_array()
            .and_then(|n| {
                n.iter().find(|n| {
                    n["id"]
                        .as_str()
                        .is_some_and(|id| id.ends_with(&format!("/{name}")))
                })
            })
            .and_then(|n| n["id"].as_str())
            .unwrap_or_else(|| panic!("no node {name} in {instances}"))
            .to_owned()
    };
    let shop_db = node(&shop, "shop-db");
    let billing_db = node(&billing, "billing-db");
    let writes = || ui.cluster.layout_writes.lock().expect("the writes").clone();
    let shop_map = "/api/v1/namespaces/shop/configmaps";

    // Where there is none: created at once, and never patched, which the
    // API server would refuse her before it looks whether one exists.
    let reply = ui
        .send_json(
            &put,
            path,
            "gina",
            &json!({"namespace": "shop", "positions": {&shop_db: {"x": 40, "y": 60}}}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    conforms(&doc, &put, path, &reply);
    assert_eq!(writes(), vec![format!("POST {shop_map}")]);

    // Someone else created it meanwhile: the creation conflicts, and the
    // save patches it.
    let reply = ui
        .send_json(
            &put,
            path,
            "alice",
            &json!({"namespace": "shop", "positions": {&shop_db: {"x": 409, "y": 0}}}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(
        writes()[1..],
        [
            format!("POST {shop_map}"),
            format!("PATCH {shop_map}/appbahn-canvas-layout"),
        ]
    );

    // Where there is one: patched, and not created.
    let reply = ui
        .send_json(
            &put,
            path,
            "alice",
            &json!({"namespace": "billing", "positions": {&billing_db: {"x": 0, "y": 0}}}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(
        writes()[3..],
        ["PATCH /api/v1/namespaces/billing/configmaps/appbahn-canvas-layout".to_owned()]
    );
}
