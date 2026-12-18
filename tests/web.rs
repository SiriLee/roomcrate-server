mod common;

use common::{Options, create_room, start_server};
use reqwest::StatusCode;

#[tokio::test]
async fn static_site_spa_cache_and_path_safety() {
    let server = start_server(Options {
        static_site: true,
        ..Options::default()
    })
    .await;

    let response = server
        .client
        .get(server.url("/"))
        .send()
        .await
        .expect("root");
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/html");
    assert_eq!(response.headers()["cache-control"], "no-cache");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    let etag = response.headers()["etag"].clone();
    assert!(response.headers().get("last-modified").is_some());
    let body = response.text().await.expect("body");
    assert!(body.contains("spa"));

    let response = server
        .client
        .get(server.url("/room/abc"))
        .send()
        .await
        .expect("spa fallback");
    assert_eq!(response.status(), 200);
    assert!(response.text().await.expect("body").contains("spa"));

    let response = server
        .client
        .get(server.url("/assets/app.js"))
        .send()
        .await
        .expect("asset");
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/javascript");
    let asset_etag = response.headers()["etag"].clone();
    assert!(response.text().await.expect("body").contains("console.log"));

    let response = server
        .client
        .head(server.url("/assets/app.js"))
        .send()
        .await
        .expect("head");
    assert_eq!(response.status(), 200);
    assert!(response.headers().get("content-length").is_some());
    assert!(response.bytes().await.expect("bytes").is_empty());

    let response = server
        .client
        .get(server.url("/assets/app.js"))
        .header("If-None-Match", asset_etag.to_str().expect("etag"))
        .send()
        .await
        .expect("conditional");
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(response.headers()["cache-control"], "no-cache");
    assert!(response.bytes().await.expect("bytes").is_empty());

    let response = server
        .client
        .get(server.url("/room/abc"))
        .header("If-None-Match", etag.to_str().expect("etag"))
        .send()
        .await
        .expect("conditional index");
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);

    let response = server
        .client
        .get(server.url("/assets/missing.js"))
        .send()
        .await
        .expect("missing asset");
    assert_eq!(response.status(), 404);

    // API paths are never served by the SPA fallback.
    let response = server
        .client
        .get(server.url("/api/v1/does-not-exist"))
        .send()
        .await
        .expect("api fallback");
    assert_eq!(response.status(), 404);
    let value: serde_json::Value = response.json().await.expect("json");
    assert_eq!(value["error"]["code"], "not_found");

    // Percent-encoded API paths are still classified as API requests.
    let response = server
        .client
        .get(server.url("/api%2fv1/does-not-exist"))
        .send()
        .await
        .expect("encoded api fallback");
    assert_eq!(response.status(), 404);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let value: serde_json::Value = response.json().await.expect("json");
    assert_eq!(value["error"]["code"], "not_found");

    // Encoded parent segments are rejected.
    let response = server
        .client
        .get(server.url("/%2e%2e/Cargo.toml"))
        .send()
        .await
        .expect("traversal");
    assert_eq!(response.status(), 404);

    // Symlinks escaping the static root are rejected.
    let web = server.static_dir.as_ref().expect("static dir");
    let outside = server.tempdir.path().join("secret.txt");
    std::fs::write(&outside, "secret").expect("outside file");
    std::os::unix::fs::symlink(&outside, web.join("leak.txt")).expect("symlink");
    let response = server
        .client
        .get(server.url("/leak.txt"))
        .send()
        .await
        .expect("symlink");
    assert_eq!(response.status(), 404);

    // Static content changes are picked up without restart.
    std::fs::write(web.join("assets/app.js"), "console.log('changed');").expect("update asset");
    let response = server
        .client
        .get(server.url("/assets/app.js"))
        .send()
        .await
        .expect("updated asset");
    assert_eq!(response.status(), 200);
    assert!(response.text().await.expect("body").contains("changed"));
}

#[tokio::test]
async fn static_disabled_returns_404_for_non_api_paths() {
    let server = start_server(Options::default()).await;
    let response = server
        .client
        .get(server.url("/"))
        .send()
        .await
        .expect("root");
    assert_eq!(response.status(), 404);

    let response = server
        .client
        .post(server.url("/"))
        .send()
        .await
        .expect("root post");
    assert_eq!(response.status(), 404);
}

#[tokio::test]
async fn cors_preflight_and_actual_requests() {
    let server = start_server(Options {
        static_site: true,
        cors: vec!["http://example.test".to_owned()],
        ..Options::default()
    })
    .await;

    let response = server
        .client
        .request(reqwest::Method::OPTIONS, server.url("/api/v1/rooms"))
        .header("Origin", "http://example.test")
        .header("Access-Control-Request-Method", "POST")
        .header("Access-Control-Request-Headers", "content-type,x-room-code")
        .send()
        .await
        .expect("preflight");
    assert_eq!(response.status(), 204);
    assert_eq!(
        response.headers()["access-control-allow-origin"],
        "http://example.test"
    );
    assert!(
        response.headers()["access-control-allow-methods"]
            .to_str()
            .expect("methods")
            .contains("POST")
    );
    assert!(
        response.headers()["access-control-allow-headers"]
            .to_str()
            .expect("headers")
            .contains("X-Room-Code")
    );
    assert_eq!(response.headers()["access-control-max-age"], "600");
    assert!(
        response
            .headers()
            .get("access-control-allow-credentials")
            .is_none()
    );

    let response = server
        .client
        .request(reqwest::Method::OPTIONS, server.url("/api/v1/rooms"))
        .header("Origin", "http://evil.test")
        .header("Access-Control-Request-Method", "POST")
        .send()
        .await
        .expect("preflight");
    assert_eq!(response.status(), 204);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );

    let (code, _) = create_room(&server).await;
    let response = server
        .client
        .get(server.url("/api/v1/room/entries"))
        .header("X-Room-Code", &code)
        .header("Origin", "http://example.test")
        .send()
        .await
        .expect("actual cors");
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()["access-control-allow-origin"],
        "http://example.test"
    );
    assert!(
        response.headers()["access-control-expose-headers"]
            .to_str()
            .expect("expose")
            .contains("Content-Disposition")
    );
    assert!(
        response
            .headers()
            .get("access-control-allow-credentials")
            .is_none()
    );

    let response = server
        .client
        .get(server.url("/api/v1/room/entries"))
        .header("X-Room-Code", &code)
        .header("Origin", "http://evil.test")
        .send()
        .await
        .expect("actual cors");
    assert_eq!(response.status(), 200);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );

    // CORS is scoped to /api/v1, not the whole /api prefix.
    let response = server
        .client
        .request(reqwest::Method::OPTIONS, server.url("/api/not-v1"))
        .header("Origin", "http://example.test")
        .header("Access-Control-Request-Method", "GET")
        .send()
        .await
        .expect("non-v1 preflight");
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );
    let response = server
        .client
        .get(server.url("/api/not-v1"))
        .header("Origin", "http://example.test")
        .send()
        .await
        .expect("non-v1 actual");
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );

    let response = server
        .client
        .get(server.url("/"))
        .header("Origin", "http://example.test")
        .send()
        .await
        .expect("static cors");
    assert_eq!(response.status(), 200);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );
}

#[tokio::test]
async fn healthz_and_common_security_headers() {
    let server = start_server(Options::default()).await;
    let response = server
        .client
        .get(server.url("/healthz"))
        .send()
        .await
        .expect("healthz");
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    let value: serde_json::Value = response.json().await.expect("json");
    assert_eq!(value["status"], "ok");

    let response = server
        .client
        .get(server.url("/api/v1/missing"))
        .send()
        .await
        .expect("missing api");
    assert_eq!(response.status(), 404);
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
}
