//! Shared application state for the HTTP server.

use crate::store::Store;

/// State cloned into every route handler.
#[derive(Clone)]
pub struct AppState {
    pub store: Store,
}

impl AppState {
    pub fn new(store: Store) -> Self {
        Self { store }
    }
}
