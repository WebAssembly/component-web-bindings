//! The format of INFALLIBLE_APIS.json, which records which WebIDL members
//! cannot throw. It is produced by the `gecko-infallible` tool from Gecko's
//! WebIDL (`[Throws]`, `[GetterThrows]`, `[SetterThrows]`). Anything not listed
//! is assumed to be fallible.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default)]
pub struct Infallible {
    pub source: Source,
    pub owners: BTreeMap<String, Entry>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Source {
    pub repo: String,
    pub rev: String,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Entry {
    #[serde(default, skip_serializing_if = "is_false")]
    pub constructor: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub operations: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub getters: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub setters: BTreeSet<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Infallible {
    pub fn check_operation(&self, owner: &str, name: &str) -> bool {
        self.owners
            .get(owner)
            .is_some_and(|e| e.operations.contains(name))
    }

    pub fn check_getter(&self, owner: &str, name: &str) -> bool {
        self.owners
            .get(owner)
            .is_some_and(|e| e.getters.contains(name))
    }

    pub fn check_setter(&self, owner: &str, name: &str) -> bool {
        self.owners
            .get(owner)
            .is_some_and(|e| e.setters.contains(name))
    }

    pub fn check_constructor(&self, owner: &str) -> bool {
        self.owners.get(owner).is_some_and(|e| e.constructor)
    }
}

impl Entry {
    pub fn is_empty(&self) -> bool {
        !self.constructor
            && self.operations.is_empty()
            && self.getters.is_empty()
            && self.setters.is_empty()
    }
}
