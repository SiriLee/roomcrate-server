use axum::routing::get;
use axum::{Router, middleware};

use crate::api;
use crate::context::AppContext;
use crate::web;

/// Build the complete HTTP application with API, health check, static hosting
/// and cross-cutting request middleware.
pub fn build_app(ctx: AppContext) -> Router {
    Router::<AppContext>::new()
        .route("/healthz", get(web::healthz))
        .nest("/api", api::router())
        .fallback(web::static_fallback)
        .layer(middleware::from_fn_with_state(
            ctx.clone(),
            api::middleware::request_middleware,
        ))
        .with_state(ctx)
}
