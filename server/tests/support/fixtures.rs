//! Provides isolated stores and canonical message fixtures for tests.
#![allow(dead_code)]

use std::sync::Arc;

use crbyok_server::{
    model::{CanonicalMessage, Origin, Role},
    storage::Store,
};

pub async fn temp_store() -> (tempfile::TempDir, Store) {
    let directory = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", directory.path().join("test.db").display());
    let vault = Arc::new(crbyok_server::secrets::MemoryVault::default());
    let store = Store::connect_with_vault(&url, vault).await.unwrap();
    (directory, store)
}

pub fn user(id: &str, text: &str) -> CanonicalMessage {
    CanonicalMessage::text(id, Role::User, Origin::User, text)
}
