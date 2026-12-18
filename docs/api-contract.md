# API 契约草案（可选）

> 配套：[README](../README.md) · [后端设计](backend-design.md) · 前端设计见 [roomcrate-web](https://github.com/narrandi/roomcrate-web)
>
> 状态：**草案 v0.2（2026-12-18），非最终协议**。仅覆盖已确定的核心概念，供前后端对齐讨论；定稿后可再转成 OpenAPI。

## 1. 约定

- 基础路径 `/api/v1`；JSON 使用 UTF-8，时间使用 RFC 3339 UTC。
- 不使用 Cookie/Session；无账户；房间的唯一标识是邀请码，没有单独的 room id。
- 认证头：
  - `X-Room-Code`：邀请码；用于读取快照、发文本、上传、下载文件。
  - `X-Host-Token`：管理 token；仅用于删除条目、关闭房间。
- 服务端支持 CORS 预检（供独立部署的前端和未来 C/S 使用），允许上述自定义请求头，不接收 Cookie 凭据。

## 2. 数据形状

文本条目：

```json
{
  "id": "e_...",
  "seq": 1,
  "kind": "text",
  "created_at": "2026-12-18T03:05:00Z",
  "sender_label": "可选展示标识",
  "source_ip": "192.168.1.108",
  "text": "分享的内容"
}
```

文件条目：

```json
{
  "id": "e_...",
  "seq": 2,
  "kind": "file",
  "created_at": "2026-12-18T03:06:00Z",
  "sender_label": null,
  "source_ip": "192.168.1.108",
  "file": {
    "name": "report.pdf",
    "size": 123456,
    "mime": "application/pdf",
    "previewable": false,
    "url": "/api/v1/files/e_..."
  }
}
```

- `id` 由服务端生成；`seq` 是房间内服务端分配的顺序号，从 1 递增，删除后允许空缺。
- `source_ip` 由服务端记录，不接受客户端提交；`sender_label` 可省略或为空，服务端清洗并限长。
- `previewable` 仅对白名单位图（JPEG/PNG/GIF/WebP）为真；`url` 是相对路径。
- `kind` 取 `text` 或 `file`。

## 3. 端点

### 3.1 创建房间

`POST /api/v1/rooms`，无认证。

成功 `201`：

```json
{
  "invite_code": "K7Q2M9XA3F",
  "host_token": "随机字符串",
  "created_at": "2026-12-18T03:00:00Z",
  "expires_at": "2026-12-19T03:00:00Z"
}
```

原始邀请码和管理 token 只在此响应中返回，客户端自行保存。受创建频率和房间总数限制。

### 3.2 读取房间快照

`GET /api/v1/room/entries`，认证 `X-Room-Code`。

成功 `200`：

```json
{
  "room": {
    "created_at": "2026-12-18T03:00:00Z",
    "expires_at": "2026-12-19T03:00:00Z"
  },
  "entries": []
}
```

`entries` 为房间当前全部条目，按 `seq` 升序。每次手动刷新读取完整快照；不提供增量、分页或实时通道。房间不存在、已关闭、已过期或重启后丢失时统一返回 `404 room_not_found`。

### 3.3 发送文本

`POST /api/v1/room/text`，认证 `X-Room-Code`，`application/json`：

```json
{
  "text": "分享的内容",
  "sender_label": "可选展示标识"
}
```

成功 `201`：`{ "entry": {文本条目} }`。文本长度、房间容量等超限时拒绝且不产生条目。

### 3.4 上传文件

`POST /api/v1/room/files`，认证 `X-Room-Code`，`multipart/form-data`：

- `file`：一个文件（每个请求一个文件；客户端多选时逐个上传）；
- `sender_label`：可选文本字段。

成功 `201`：`{ "entry": {文件条目} }`。上传完整接收后才产生条目；失败或超限不留下可见内容或残余文件。

### 3.5 删除条目

`DELETE /api/v1/room/entries/{entry_id}`，认证 `X-Host-Token`。

成功 `204`；条目及其文件立即删除，顺序号不重排。仅创建者可用；普通邀请码持有者无权删除。

### 3.6 关闭房间

`POST /api/v1/room/close`，认证 `X-Host-Token`。

成功 `204`；房间、条目、文件全部立即删除，邀请码与管理 token 失效。

### 3.7 下载/预览文件

`GET /api/v1/files/{entry_id}`，认证：邀请码。

- 服务端返回文件流和正确的 `Content-Type`、`Content-Disposition`；仅可预览的位图允许内联，其余作为附件下载。
- C/S 与 fetch 请求用 `X-Room-Code` 头；B/S 的原生图片预览/下载链接不能加自定义头，**建议文件 GET 额外接受查询参数 `code`**（仅此路径，日志脱敏）；最终方案待团队确认（也备选同源 Cookie 或前端 fetch+blob）。

## 4. 错误响应

```json
{
  "error": {
    "code": "room_not_found",
    "message": "房间不存在或已关闭"
  }
}
```

基本错误码：

| HTTP | code | 含义 |
|---|---|---|
| 400 | `invalid_request` | 请求格式/字段错误 |
| 403 | `invalid_host_token` | 管理 token 缺失或无效 |
| 404 | `room_not_found` | 邀请码不对应活跃房间（错误、关闭、过期、重启后丢失） |
| 404 | `entry_not_found` | 条目不存在或已删除 |
| 413 | `content_too_large` | 文本/文件/请求体超过限制 |
| 429 | `rate_limited` | 创建房间或猜码等受到频率限制 |
| 507 | `storage_exceeded` | 房间或全服存储不足 |
| 500 | `internal_error` | 服务端错误 |

`message` 仅作展示兜底；客户端以 `code` 为准。具体限额数值和细分错误码在实现阶段确定；不自动删除旧内容来腾空间。

## 5. 待确认与暂不包含

- **待确认**：B/S 文件 GET 的邀请码携带方式（见 3.7）。
- 不包含：账户/会话、房间列表与管理 Web 接口、实时推送/事件流、增量拉取、分页、并发控制细节、管理员 API。限额数值、上传失败的细分表现等实现细节落地时补齐。
