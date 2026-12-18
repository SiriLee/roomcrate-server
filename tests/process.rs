use std::fs::{self, File};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use reqwest::Client;
use serde_json::Value;

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind free port")
        .local_addr()
        .expect("local address")
        .port()
}

fn write_config(path: &Path, port: u16, data_dir: &Path, admin_socket: &Path) {
    let text = format!(
        "listen = \"127.0.0.1:{port}\"\ndata_dir = {:?}\nadmin_socket = {:?}\n",
        data_dir.to_string_lossy(),
        admin_socket.to_string_lossy()
    );
    fs::write(path, text).expect("write config");
}

fn spawn_server(config: &Path, log: &Path) -> ChildGuard {
    let stdout = File::create(log).expect("create log file");
    let stderr = stdout.try_clone().expect("clone log file");
    let child = Command::new(env!("CARGO_BIN_EXE_roomcrate"))
        .args(["serve", "--config", config.to_str().expect("config path")])
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn roomcrate");
    ChildGuard { child: Some(child) }
}

struct ChildGuard {
    child: Option<Child>,
}

impl ChildGuard {
    fn pid(&self) -> u32 {
        self.child.as_ref().expect("running child").id()
    }

    async fn stop_gracefully(&mut self) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let status = Command::new("kill")
            .arg("-TERM")
            .arg(child.id().to_string())
            .status()
            .expect("run kill");
        assert!(status.success(), "sending SIGTERM failed");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match child.try_wait().expect("try_wait") {
                Some(status) => {
                    assert!(status.success(), "server exited with {status:?}");
                    self.child = None;
                    return;
                }
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("server did not stop within 10 seconds");
                }
                None => tokio::time::sleep(Duration::from_millis(25)).await,
            }
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

async fn wait_healthy(client: &Client, base: &str) {
    for _ in 0..200 {
        if let Ok(response) = client.get(format!("{base}/healthz")).send().await
            && response.status().is_success()
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("server at {base} did not become healthy");
}

fn dir_is_empty(path: &Path) -> bool {
    fs::read_dir(path)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(true)
}

#[tokio::test]
async fn graceful_shutdown_restart_and_log_redaction() {
    let tempdir = tempfile::tempdir().expect("tempdir");
    let data_dir = tempdir.path().join("data");
    let admin_socket = tempdir.path().join("admin.sock");
    let config_path = tempdir.path().join("config.toml");
    let log_path = tempdir.path().join("server.log");
    let port = free_port();
    write_config(&config_path, port, &data_dir, &admin_socket);

    let mut server = spawn_server(&config_path, &log_path);
    let base = format!("http://127.0.0.1:{port}");
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("client");
    wait_healthy(&client, &base).await;

    // A second instance with the same data directory must refuse to start.
    let second = Command::new(env!("CARGO_BIN_EXE_roomcrate"))
        .args(["serve", "--config", config_path.to_str().expect("path")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("second instance");
    assert!(!second.success(), "second instance must not start");

    // The admin CLI talks to the running daemon.
    let output = Command::new(env!("CARGO_BIN_EXE_roomcrate"))
        .args([
            "admin",
            "--config",
            config_path.to_str().expect("path"),
            "status",
        ])
        .output()
        .expect("admin cli");
    assert!(output.status.success(), "admin CLI failed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("rooms:"));
    assert!(stdout.contains("max_rooms = 20"));
    let output = Command::new(env!("CARGO_BIN_EXE_roomcrate"))
        .env("ROOMCRATE_CONFIG", &config_path)
        .args(["admin", "status"])
        .output()
        .expect("admin cli via env");
    assert!(
        output.status.success(),
        "admin CLI should accept ROOMCRATE_CONFIG"
    );

    let created: Value = client
        .post(format!("{base}/api/v1/rooms"))
        .send()
        .await
        .expect("create")
        .json()
        .await
        .expect("create json");
    let code = created["invite_code"].as_str().expect("code").to_owned();
    let host_token = created["host_token"].as_str().expect("token").to_owned();
    let json_output = Command::new(env!("CARGO_BIN_EXE_roomcrate"))
        .args([
            "admin",
            "--config",
            config_path.to_str().expect("path"),
            "--json",
            "rooms",
        ])
        .output()
        .expect("admin cli json");
    assert!(json_output.status.success());
    let rooms: Value = serde_json::from_slice(&json_output.stdout).expect("admin json");
    assert_eq!(rooms.as_array().expect("rooms").len(), 1);
    let secret_text = format!("SECRET_TEXT_{}", std::process::id());
    let secret_label = format!("SECRET_LABEL_{}", std::process::id());
    let secret_file_name = format!("SECRET_FILE_{}.txt", std::process::id());
    let response = client
        .post(format!("{base}/api/v1/room/text"))
        .header("X-Room-Code", &code)
        .json(&serde_json::json!({"text": secret_text, "sender_label": secret_label}))
        .send()
        .await
        .expect("text");
    assert_eq!(response.status(), 201);
    let upload = client
        .post(format!("{base}/api/v1/room/files"))
        .header("X-Room-Code", &code)
        .multipart(
            reqwest::multipart::Form::new().part(
                "file",
                reqwest::multipart::Part::bytes(b"SECRET_FILE_BODY".to_vec())
                    .file_name(secret_file_name.clone()),
            ),
        )
        .send()
        .await
        .expect("upload");
    assert_eq!(upload.status(), 201);
    let upload: Value = upload.json().await.expect("upload json");
    let file_url = upload["entry"]["file"]["url"]
        .as_str()
        .expect("file url")
        .to_owned();
    let download = client
        .get(format!("{base}{file_url}?code={code}"))
        .send()
        .await
        .expect("download");
    assert_eq!(download.status(), 200);
    let _ = download.bytes().await.expect("download bytes");

    let pid = server.pid();
    assert!(pid > 0);
    server.stop_gracefully().await;

    // Managed directories are emptied and the admin socket is removed.
    assert!(dir_is_empty(&data_dir.join("rooms")));
    assert!(dir_is_empty(&data_dir.join("tmp")));
    assert!(!admin_socket.exists());
    assert!(data_dir.join(".roomcrate").exists());

    let log = fs::read_to_string(&log_path).expect("read log");
    assert!(log.contains("\"message\":\"request\""));
    assert!(log.contains("shutdown signal received"));
    for needle in [
        code.as_str(),
        host_token.as_str(),
        secret_text.as_str(),
        secret_label.as_str(),
        secret_file_name.as_str(),
        "SECRET_FILE_BODY",
        "?code=",
    ] {
        assert!(!log.contains(needle), "log leaked {needle}");
    }

    // A fresh process on the same data directory must not resurrect the room.
    let port2 = free_port();
    let config2 = tempdir.path().join("config2.toml");
    write_config(&config2, port2, &data_dir, &admin_socket);
    let mut server2 = spawn_server(&config2, &tempdir.path().join("server2.log"));
    let base2 = format!("http://127.0.0.1:{port2}");
    wait_healthy(&client, &base2).await;
    let response = client
        .get(format!("{base2}/api/v1/room/entries"))
        .header("X-Room-Code", &code)
        .send()
        .await
        .expect("snapshot");
    assert_eq!(response.status(), 404);
    let value: Value = response.json().await.expect("error json");
    assert_eq!(value["error"]["code"], "room_not_found");
    server2.stop_gracefully().await;
}
