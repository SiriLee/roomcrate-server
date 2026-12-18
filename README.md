# RoomCrate Server

RoomCrate 的后端服务：一个无账户、凭邀请码访问的局域网临时投递房。房间内共享文本与文件，创建者手动关闭或最长 24 小时到期；关闭、到期或服务重启即清空。

服务同时提供 `/api/v1` HTTP API 和可选的前端静态资源托管。前端项目见 [roomcrate-web](https://github.com/narrandi/roomcrate-web)。

## 功能

- 6 位 Crockford Base32 邀请码；服务端只保存邀请码和管理 token 的摘要。
- 文本与文件条目共用房间内顺序；文件流式上传，完整接收后才可见。
- 文件大小、房间/全服存储、条目数、并发上传和每 IP 创建/猜码频率限制。
- 创建者可用管理 token 删除条目或关闭房间；房间重启即清空，不落数据库。
- 可选的同源前端静态资源托管、SPA 回退、精确来源 CORS 白名单。
- 本机 Unix socket 管理 CLI：`status`、`rooms`、`close`、`cleanup`、`set-limit`。
- JSON 结构化日志，不记录邀请码、token、文本、文件名或文件内容。
- `/healthz` 健康检查。

## 技术栈

Rust（stable `1.98.1`，固定于 `rust-toolchain.toml`；edition 2024）、`tokio`、`axum`、`serde`、`clap`、`tracing`；单二进制 `roomcrate`，同时作为守护进程和管理 CLI。

## 快速开始

需要 Linux 环境（管理 socket 与权限检查使用 Unix 特性）和 Rust stable 工具链。

```bash
cargo build --release
./target/release/roomcrate --help
```

创建配置（示例占位路径按实际部署替换）：

```toml
listen = "127.0.0.1:8080"            # required; use a LAN address for LAN access
data_dir = "/path/to/roomcrate-data" # required
admin_socket = "/path/to/roomcrate-admin.sock" # required
# static_dir = "/path/to/roomcrate-web"       # optional; must contain index.html
cors_origins = []                    # optional; exact origins, no wildcards
trusted_proxies = []                 # optional; CIDRs of reverse proxies
log_level = "info"                   # trace/debug/info/warn/error

[limits]
max_rooms = 20
max_file_size_bytes = 268435456       # 256 MiB
max_room_storage_bytes = 1073741824   # 1 GiB
max_total_storage_bytes = 21474836480 # 20 GiB
max_entries_per_room = 500
max_text_bytes = 16384
max_label_chars = 32
max_filename_chars = 255
max_concurrent_uploads = 4
max_concurrent_uploads_per_room = 2
create_rooms_per_hour_per_ip = 3
guess_failures_per_minute_per_ip = 5
guess_cooldown_seconds = 60
```

启动与检查：

```bash
./target/release/roomcrate serve --config /path/to/config.toml
curl http://127.0.0.1:8080/healthz
./target/release/roomcrate admin --config /path/to/config.toml status
```

- 配置也可由环境变量 `ROOMCRATE_CONFIG` 提供路径；`--config` 优先。
- 未知配置键、未知限额键、零值或非法值会阻止启动。
- `listen`、`data_dir`、`admin_socket` 必须显式配置。
- `static_dir` 配置后必须存在且包含 `index.html`。
- 除数值限额和限速外，配置修改需要重启；当前版本重启会清空所有房间。
- `data_dir` 是专用目录：服务使用 `.roomcrate` 标记和单实例锁；目录非空且无标记时拒绝启动，启动时只清理 `rooms/` 与 `tmp/`。

## 管理 CLI

```bash
roomcrate admin --config <path> status
roomcrate admin --config <path> rooms
roomcrate admin --config <path> close <room-id>
roomcrate admin --config <path> cleanup
roomcrate admin --config <path> set-limit <key> <positive-integer>
roomcrate admin --config <path> --json status
```

- 通过本机 Unix domain socket 与本机按行分隔 JSON 协议通信；socket 权限 `0600`，只接受 root 或服务用户连接。
- `rooms` 只显示内部房间 ID、时间、条目数和用量，不显示邀请码、管理 token、文本或文件名。
- `set-limit` 可在线修改所有 `[limits]` 键，立即生效但只存在内存中，不写配置文件；降低限额不删除已有内容。
- 管理操作日志记录调用者 UID。

## 静态前端托管

`static_dir` 可选。配置后，服务按以下优先级处理请求：`/healthz` → `/api/*` → 静态文件 → SPA 回退。

- 非 API 的 GET/HEAD 命中文件直接返回；无扩展名且不存在的路径返回 `index.html`；带扩展名但不存在返回 404。
- 不提供目录列表；阻止目录穿越和符号链接逃逸。
- 静态文件使用 ETag/Last-Modified、`Cache-Control: no-cache`，更新无需重启。
- 静态资源不应用 CORS；前端同源请求相对路径 `/api/v1`。
- 未配置 `static_dir` 时仅提供 API 与 `/healthz`。

## HTTP API

基础路径 `/api/v1`；完整字段、错误码和行为以 [API 契约](docs/api-contract.md) 为准。

| 方法与路径 | 认证 | 用途 |
|---|---|---|
| `POST /api/v1/rooms` | 无 | 创建房间，返回原始邀请码、管理 token 和时间 |
| `GET /api/v1/room/entries` | `X-Room-Code` | 读取房间完整快照 |
| `POST /api/v1/room/text` | `X-Room-Code` | 发送文本条目 |
| `POST /api/v1/room/files` | `X-Room-Code` | 上传一个文件（multipart） |
| `DELETE /api/v1/room/entries/{entry_id}` | `X-Host-Token` | 删除单条内容 |
| `POST /api/v1/room/close` | `X-Host-Token` | 关闭并销毁房间 |
| `GET /api/v1/files/{entry_id}` | `X-Room-Code` 或 `?code=` | 下载/预览文件 |
| `GET /healthz` | 无 | 健康检查 |

所有错误使用 `{"error":{"code":"...","message":"..."}}`。`401` 不使用：邀请码认证失败统一 `404 room_not_found`，管理 token 失败统一 `403 invalid_host_token`。文件 GET 的查询参数 `?code=` 仅对该路径生效，应用日志不记录查询串。

## 安全边界

- 当前只接受受控局域网/WireGuard 内的明文 HTTP，不提供 HTTPS/TLS 终止，不用于传输敏感密钥。
- 邀请码长度（6 位）和按 IP 限速已按局域网场景定案；如暴露到公网，必须重新评估邀请码长度与全局限速。
- 文件只有 JPEG/PNG/GIF/WebP 按嗅探类型内联；其他文件以附件 + `application/octet-stream` 下载，并带 `X-Content-Type-Options: nosniff`。
- API 与文件响应 `Cache-Control: no-store`；所有响应带 `Referrer-Policy: no-referrer`。
- 默认不信任 `X-Forwarded-For`；只有来自配置的 `trusted_proxies` CIDR 的连接才会被采信。
- 具体主机、部署路径、systemd 服务文件和运维凭据属于内部信息，不写入本仓库。

## 开发与测试

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-targets --locked
```

测试覆盖：

- 单元测试：凭证、限速、配置、校验、MIME/文件名、存储与状态机；
- 集成测试：HTTP API 契约、错误映射、静态托管、CORS、管理 socket 与 CLI 进程生命周期；
- 进程级测试：SIGTERM 清理、重启清空、单实例锁、管理 CLI 与日志脱敏；
- 属性测试：文件名/展示标识清洗不变量；
- 并发测试：配额预约、并发上传名额、关房取消上传与限额在线调整。

CI 与发布：

- `.github/workflows/ci.yml` 在 push/PR 上执行格式、Clippy、测试、release 构建和依赖安全审计。
- `.github/workflows/release.yml` 在 `v*` 标签或手动触发时构建 `x86_64-unknown-linux-musl` 静态二进制、生成 SHA-256 并上传发布制品。
- 服务器部署使用原生二进制；部署步骤、服务文件和密钥由内部运维流程维护，不放在公开仓库中。

## 文档

- [后端设计](docs/backend-design.md)
- [API 契约](docs/api-contract.md)（v1.0 定稿）
- 浏览器端项目：[roomcrate-web](https://github.com/narrandi/roomcrate-web)

## 项目状态

核心服务、测试和 CI 已实现；当前为 `0.1.0`。重启清空房间、无长期存储和无 HTTPS 是设计边界而非缺陷。
