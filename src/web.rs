use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use axum::body::Body;
use axum::extract::{OriginalUri, State};
use axum::http::{
    HeaderMap, HeaderValue, Method, StatusCode,
    header::{self},
};
use axum::response::{IntoResponse, Response};
use percent_encoding::percent_decode_str;
use tokio_util::io::ReaderStream;
use tracing::warn;

use crate::context::AppContext;
use crate::error::ApiError;
use crate::http_util::{empty_response, json_response};

#[derive(Debug)]
pub struct StaticSite {
    root: PathBuf,
    index: PathBuf,
}

impl StaticSite {
    pub fn new(dir: &Path) -> io::Result<Self> {
        let root = fs::canonicalize(dir)?;
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "static path is not a directory",
            ));
        }
        let index = fs::canonicalize(root.join("index.html")).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("static directory must contain index.html: {error}"),
            )
        })?;
        if !index.is_file() || !index.starts_with(&root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "static index.html must be a file inside the static directory",
            ));
        }
        Ok(Self { root, index })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

pub async fn healthz() -> Response {
    let mut response = json_response(StatusCode::OK, &serde_json::json!({ "status": "ok" }));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub async fn static_fallback(
    State(ctx): State<AppContext>,
    method: Method,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return ApiError::not_found().into_response();
    }
    if method != Method::GET && method != Method::HEAD {
        let mut response = empty_response(StatusCode::METHOD_NOT_ALLOWED);
        response
            .headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
        return response;
    }
    let Some(site) = ctx.static_site.as_deref() else {
        return empty_response(StatusCode::NOT_FOUND);
    };
    let head = method == Method::HEAD;

    let decoded = match percent_decode_str(path).decode_utf8() {
        Ok(value) => value,
        Err(_) => return empty_response(StatusCode::NOT_FOUND),
    };
    if decoded.contains('\0') || decoded.contains('\\') {
        return empty_response(StatusCode::NOT_FOUND);
    }
    let segments: Vec<&str> = decoded
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments
        .iter()
        .any(|segment| *segment == "." || *segment == "..")
    {
        return empty_response(StatusCode::NOT_FOUND);
    }

    let mut candidate = site.root.clone();
    for segment in &segments {
        candidate.push(segment);
    }
    if segments.is_empty() {
        return serve_static_file(site, &site.index, head, &headers).await;
    }

    match tokio::fs::metadata(&candidate).await {
        Ok(metadata) if metadata.is_file() => {
            let canonical = match tokio::fs::canonicalize(&candidate).await {
                Ok(path) => path,
                Err(_) => return empty_response(StatusCode::NOT_FOUND),
            };
            if !canonical.starts_with(&site.root) {
                return empty_response(StatusCode::NOT_FOUND);
            }
            serve_static_file(site, &canonical, head, &headers).await
        }
        Ok(_) => spa_or_not_found(site, &segments, head, &headers).await,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            spa_or_not_found(site, &segments, head, &headers).await
        }
        Err(error) => {
            warn!(path = %candidate.display(), %error, "failed to stat static file");
            empty_response(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

async fn spa_or_not_found(
    site: &StaticSite,
    segments: &[&str],
    head: bool,
    headers: &HeaderMap,
) -> Response {
    let last = segments.last().copied().unwrap_or_default();
    if Path::new(last).extension().is_some() {
        return empty_response(StatusCode::NOT_FOUND);
    }
    serve_static_file(site, &site.index, head, headers).await
}

async fn serve_static_file(
    site: &StaticSite,
    path: &Path,
    head: bool,
    headers: &HeaderMap,
) -> Response {
    // Reject non-regular files before opening: opening a FIFO would block.
    match tokio::fs::metadata(path).await {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return empty_response(StatusCode::NOT_FOUND),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return empty_response(StatusCode::NOT_FOUND);
        }
        Err(error) => {
            warn!(path = %path.display(), %error, "failed to stat static file");
            return empty_response(StatusCode::INTERNAL_SERVER_ERROR);
        }
    }
    let file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return empty_response(StatusCode::NOT_FOUND);
        }
        Err(error) => {
            warn!(path = %path.display(), %error, "failed to open static file");
            return empty_response(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    // Check the opened descriptor, not the path, so a symlink swapped in after
    // validation cannot redirect the response outside the static root.
    if !opened_file_within_root(&file, site.root()) {
        return empty_response(StatusCode::NOT_FOUND);
    }
    let metadata = match file.metadata().await {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return empty_response(StatusCode::NOT_FOUND),
        Err(error) => {
            warn!(path = %path.display(), %error, "failed to stat static file");
            return empty_response(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };

    let modified = metadata.modified().ok();
    let modified_nanos = modified
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let etag = format!("\"{:x}-{:x}\"", metadata.len(), modified_nanos);
    let last_modified = modified.map(httpdate::fmt_http_date);

    if let Some(value) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
    {
        let matched = value.split(',').any(|tag| {
            let tag = tag.trim();
            tag == "*" || tag == etag || tag.strip_prefix("W/") == Some(etag.as_str())
        });
        if matched {
            return not_modified_response(&etag, last_modified.as_deref());
        }
    } else if let Some(value) = headers
        .get(header::IF_MODIFIED_SINCE)
        .and_then(|value| value.to_str().ok())
        && let (Some(modified), Ok(since)) = (modified, httpdate::parse_http_date(value))
        && unix_seconds(modified) <= unix_seconds(since)
    {
        return not_modified_response(&etag, last_modified.as_deref());
    }

    let mut response = if head {
        empty_response(StatusCode::OK)
    } else {
        Response::new(Body::from_stream(ReaderStream::new(file)))
    };
    let content_type = mime_guess::from_path(path)
        .first_or_octet_stream()
        .to_string();
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::from_str(&metadata.len().to_string()) {
        headers.insert(header::CONTENT_LENGTH, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if let Ok(value) = HeaderValue::from_str(&etag) {
        headers.insert(header::ETAG, value);
    }
    if let Some(last_modified) = last_modified
        && let Ok(value) = HeaderValue::from_str(&last_modified)
    {
        headers.insert(header::LAST_MODIFIED, value);
    }
    response
}

fn opened_file_within_root(file: &tokio::fs::File, root: &Path) -> bool {
    let fd = file.as_raw_fd();
    match fs::read_link(format!("/proc/self/fd/{fd}")) {
        Ok(path) => path.starts_with(root),
        Err(_) => false,
    }
}

fn not_modified_response(etag: &str, last_modified: Option<&str>) -> Response {
    let mut response = empty_response(StatusCode::NOT_MODIFIED);
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(etag) {
        headers.insert(header::ETAG, value);
    }
    if let Some(last_modified) = last_modified
        && let Ok(value) = HeaderValue::from_str(last_modified)
    {
        headers.insert(header::LAST_MODIFIED, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

fn unix_seconds(time: std::time::SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_site_rejects_index_symlink_escape() {
        let dir = tempfile::tempdir().expect("tempdir");
        let web = dir.path().join("web");
        fs::create_dir(&web).expect("web dir");
        let outside = dir.path().join("outside.html");
        fs::write(&outside, "outside").expect("outside index");
        std::os::unix::fs::symlink(&outside, web.join("index.html")).expect("symlink");
        assert!(StaticSite::new(&web).is_err());
    }
}
