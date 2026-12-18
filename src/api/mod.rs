pub mod handlers;
pub mod middleware;

use axum::Router;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};

use crate::context::AppContext;
use crate::error::ApiError;

pub fn router() -> Router<AppContext> {
    Router::new()
        .route("/v1/rooms", post(handlers::create_room))
        .route(
            "/v1/room/entries",
            get(handlers::snapshot).head(reject_head),
        )
        .route("/v1/room/text", post(handlers::send_text))
        .route("/v1/room/files", post(handlers::upload_file))
        .route(
            "/v1/room/entries/{entry_id}",
            delete(handlers::delete_entry),
        )
        .route("/v1/room/close", post(handlers::close_room))
        .route(
            "/v1/files/{entry_id}",
            get(handlers::download_file).head(reject_head),
        )
        .fallback(handlers::api_not_found)
}

async fn reject_head() -> Response {
    let mut response = ApiError::method_not_allowed().into_response();
    response
        .headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("GET"));
    response
}
