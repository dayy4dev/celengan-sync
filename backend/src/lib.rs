pub mod auth;
pub mod config;
pub mod error;
pub mod routes;
pub mod state;

use axum::{
    http::{HeaderValue, Method},
    routing::{get, post},
    Router,
};
use tower_http::{
    cors::{Any, CorsLayer},
    trace::TraceLayer,
};

use crate::state::AppState;

pub fn build_router(state: AppState) -> Router {
    let cors = build_cors(&state.config.cors_origin);

    Router::new()
        .route("/health", get(routes::health::health_check))
        .route("/api/v1/auth/dev-login", post(routes::auth::dev_login))
        .route("/api/v1/auth/me", get(routes::auth::me))
        .route("/api/v1/sync/push", post(routes::sync::push))
        .route("/api/v1/sync/pull", get(routes::sync::pull))
        .route("/api/v1/sync/events", get(routes::sync::events))
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(state)
}

fn build_cors(cors_origin: &str) -> CorsLayer {
    let methods = [Method::GET, Method::POST, Method::OPTIONS];
    let base = CorsLayer::new().allow_methods(methods).allow_headers(Any);

    if cors_origin.trim() == "*" {
        return base.allow_origin(Any);
    }

    let origins: Vec<HeaderValue> = cors_origin
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter_map(|s| HeaderValue::from_str(s).ok())
        .collect();

    if origins.is_empty() {
        base.allow_origin(Any)
    } else {
        base.allow_origin(origins)
    }
}
