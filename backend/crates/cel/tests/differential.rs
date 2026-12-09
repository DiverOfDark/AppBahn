//! `tests/data/differential.json`, the input of the end-to-end test that has
//! a Kubernetes API server confirm every value, matches what the engine
//! gives the corpus now. `UPDATE_DIFFERENTIAL=1` writes it.

mod support;

use support::corpus::{Corpus, data};
use support::differential;

#[test]
fn differential_json_is_current() {
    let built = differential::build(&Corpus::load()).expect("every value evaluates");
    let path = data().join("differential.json");
    if std::env::var_os("UPDATE_DIFFERENTIAL").is_some() {
        let text = serde_json::to_string_pretty(&built).expect("JSON") + "\n";
        std::fs::write(&path, text).expect("write differential.json");
    }
    let current: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("differential.json reads"))
            .expect("differential.json is JSON");
    assert!(
        built["rules"].as_array().is_some_and(|r| r.len() >= 100),
        "the corpus gives {} rules",
        built["rules"]
    );
    assert!(
        current == built,
        "the engine gives other values than differential.json; run with UPDATE_DIFFERENTIAL=1"
    );
}
