//! `appbahn lint`: the controller's check of templates, on files. Every
//! `ResourceTemplate` in the files is checked as the controller checks it
//! before generating its kind, against the `Contract`s in the same files,
//! those it provides and those of its slots;
//! each fault is shown at its place in its file.

use std::collections::BTreeMap;
use std::path::PathBuf;

use appbahn_api::{Contract, ContractSpec, ResourceTemplate, ResourceTemplateSpec};
use appbahn_template::{Checked, Rejection, Step, check, check_contracts};

use crate::documents::{self, Document, Fault};

/// The contracts among the documents, by their object name, and the
/// documents that are not valid contracts.
pub fn contracts(documents: &[Document]) -> (BTreeMap<String, ContractSpec>, Vec<Fault>) {
    let mut out = BTreeMap::new();
    let mut faults = Vec::new();
    for document in documents.iter().filter(|d| d.is::<Contract>()) {
        let name = document.value["metadata"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        match serde_json::from_value(document.value["spec"].clone()) {
            Ok(spec) => {
                out.insert(name, spec);
            }
            Err(e) => faults
                .push(document.fault(&[Step::Key("spec".into())], format!("not a Contract: {e}"))),
        }
    }
    (out, faults)
}

/// A template's spec, read from its document.
pub fn template(document: &Document) -> Result<ResourceTemplateSpec, Fault> {
    serde_json::from_value(document.value["spec"].clone()).map_err(|e| {
        document.fault(
            &[Step::Key("spec".into())],
            format!("not a ResourceTemplate: {e}"),
        )
    })
}

/// Checks a template as the controller does, against these contracts; a
/// rejection is a fault at its place in the document.
pub fn check_template(
    document: &Document,
    spec: &ResourceTemplateSpec,
    contracts: &BTreeMap<String, ContractSpec>,
) -> Result<Checked, Fault> {
    check(spec)
        .and_then(|checked| check_contracts(spec, |name| contracts.get(name)).map(|()| checked))
        .map_err(|rejection| fault(document, &rejection))
}

/// A rejection of the template in `document`, at its place.
pub fn fault(document: &Document, rejection: &Rejection) -> Fault {
    let mut path = vec![Step::Key("spec".into())];
    path.extend(rejection.at.iter().cloned());
    document.fault(&path, rejection.to_string())
}

/// Checks every template in the files and returns the faults found, in the
/// order of the files: the first of each template, and every file that
/// cannot be read.
pub fn lint(files: &[PathBuf]) -> Vec<Fault> {
    let mut faults = Vec::new();
    let mut documents = Vec::new();
    for file in files {
        match documents::read(file) {
            Ok(found) => documents.extend(found),
            Err(fault) => faults.push(fault),
        }
    }
    let (contracts, invalid) = contracts(&documents);
    faults.extend(invalid);
    for document in documents.iter().filter(|d| d.is::<ResourceTemplate>()) {
        let checked =
            template(document).and_then(|spec| check_template(document, &spec, &contracts));
        if let Err(fault) = checked {
            faults.push(fault);
        }
    }
    faults
}
