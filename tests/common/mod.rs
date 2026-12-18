#![allow(dead_code)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, UnixStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use roomcrate::admin::{AdminRequest, AdminResponse, AdminServer};
use roomcrate::app::build_app;
use roomcrate::clock::{Clock, ManualClock, SystemClock};
use roomcrate::config::{Config, Limits};
use roomcrate::context::AppContext;
use roomcrate::state::AppState;
use roomcrate::store::DataStore;
use roomcrate::web::StaticSite;

#[derive(Default)]
pub struct Options {
    pub limits: Limits,
    pub cors: Vec<String>,
    pub trusted_proxies: Vec<String>,
    pub static_site: bool,
    pub manual_clock: bool,
}

pub struct TestServer {
    pub base: String,
    pub client: Client,
    pub state: Arc<AppState>,
    pub manual_clock: Option<Arc<ManualClock>>,
    pub admin_socket: PathBuf,
    pub static_dir: Option<PathBuf>,
    pub tempdir: tempfile::TempDir,
    server: JoinHandle<()>,
    admin_task: JoinHandle<()>,
    admin_shutdown: CancellationToken,
}

impl TestServer {
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.admin_shutdown.cancel();
        self.server.abort();
        self.admin_task.abort();
    }
}

pub async fn start_server(options: Options) -> TestServer {
    let tempdir = tempfile::tempdir().expect("tempdir");
    let data_dir = tempdir.path().join("data");
    let admin_socket = tempdir.path().join("admin.sock");
    let static_dir = options.static_site.then(|| tempdir.path().join("web"));
    if let Some(dir) = &static_dir {
        std::fs::create_dir_all(dir.join("assets")).expect("static assets dir");
        std::fs::write(dir.join("index.html"), "<!doctype html><title>spa</title>").expect("index");
        std::fs::write(dir.join("assets/app.js"), "console.log('app');").expect("asset");
    }

    let trusted_proxies = options
        .trusted_proxies
        .iter()
        .map(|value| value.parse().expect("trusted proxy CIDR"))
        .collect();
    let config = Config {
        listen: "127.0.0.1:0".parse().expect("listen address"),
        data_dir: data_dir.clone(),
        admin_socket: admin_socket.clone(),
        static_dir: static_dir.clone(),
        cors_origins: options.cors,
        trusted_proxies,
        log_level: "info".to_owned(),
        limits: options.limits,
    };

    let store = DataStore::prepare(&data_dir).expect("data store");
    let static_site = static_dir
        .as_ref()
        .map(|dir| Arc::new(StaticSite::new(dir).expect("static site")));
    let (clock, manual_clock): (Arc<dyn Clock>, Option<Arc<ManualClock>>) = if options.manual_clock
    {
        let clock = Arc::new(ManualClock::new(time::macros::datetime!(
            2026-12-18 03:00:00 UTC
        )));
        (clock.clone(), Some(clock))
    } else {
        (Arc::new(SystemClock), None)
    };
    let state = AppState::new(config, store, clock);
    let ctx = AppContext {
        state: state.clone(),
        static_site,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("local addr");
    let app = build_app(ctx);
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("server");
    });

    let admin_server = AdminServer::bind(&state).await.expect("admin bind");
    let admin_shutdown = CancellationToken::new();
    let admin_state = state.clone();
    let admin_shutdown_task = admin_shutdown.clone();
    let admin_task = tokio::spawn(async move {
        admin_server
            .run(admin_state, admin_shutdown_task)
            .await
            .expect("admin server");
    });

    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("http client");
    TestServer {
        base: format!("http://{address}"),
        client,
        state,
        manual_clock,
        admin_socket,
        static_dir,
        tempdir,
        server,
        admin_task,
        admin_shutdown,
    }
}

pub async fn create_room(server: &TestServer) -> (String, String) {
    let response = server
        .client
        .post(server.url("/api/v1/rooms"))
        .send()
        .await
        .expect("create room");
    assert_eq!(response.status(), 201);
    let value: Value = response.json().await.expect("json");
    (
        value["invite_code"]
            .as_str()
            .expect("invite code")
            .to_owned(),
        value["host_token"].as_str().expect("host token").to_owned(),
    )
}

pub async fn admin_request(server: &TestServer, request: &AdminRequest) -> AdminResponse {
    let stream = UnixStream::connect(&server.admin_socket)
        .await
        .expect("connect admin");
    let (reader, mut writer) = stream.into_split();
    let mut payload = serde_json::to_vec(request).expect("serialize admin request");
    payload.push(b'\n');
    writer
        .write_all(&payload)
        .await
        .expect("write admin request");
    writer.flush().await.expect("flush admin request");
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .await
        .expect("read admin response");
    assert!(!line.is_empty(), "admin socket closed without a response");
    serde_json::from_str(&line).expect("admin response json")
}
