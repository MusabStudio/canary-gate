//! Canary Gate server: axum routes, SQLite store, and the embedded dashboard.

pub mod api;
pub mod pages;
pub mod state;
pub mod store;

pub use state::AppState;
pub use store::Store;

use anyhow::Context;
use axum::Router;
use tokio::net::TcpListener;

/// Server version reported by `/v1/health` and shown in the dashboard.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Build the complete HTTP application (API, dashboard pages, static assets).
pub fn router(state: AppState) -> Router {
    Router::new()
        .merge(api::router())
        .merge(pages::router())
        .with_state(state)
}

/// Serve the application on an already-bound listener until shutdown.
pub async fn serve(listener: TcpListener, state: AppState) -> anyhow::Result<()> {
    axum::serve(listener, router(state))
        .await
        .context("serving HTTP")?;
    Ok(())
}
