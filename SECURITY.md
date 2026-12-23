# 安全策略

## 报告漏洞

请勿通过公开 Issue 报告安全漏洞。请使用 GitHub 的私密漏洞报告功能：

<https://github.com/narrandi/roomcrate-server/security/advisories/new>

报告中请说明影响范围、复现步骤，以及受影响的版本或提交。维护者确认后会尽快回复。

## 安全边界

- 服务自身不终止 HTTPS：可直接在受控局域网 / WireGuard 内使用明文 HTTP，也可部署在提供 HTTPS 与访问控制的反向代理之后。生产或跨不可信网络部署必须由反向代理或外部入口提供 HTTPS 与准入控制，不用于传输敏感密钥。
- 邀请码长度（6 位）和按 IP 限速已按局域网场景定案；不可信网络部署应在入口层增加认证与限速，并配合 `trusted_proxies` 保留真实客户端 IP，不能只依赖邀请码作为公网防线。
- 文件只有 JPEG / PNG / GIF / WebP 按嗅探类型内联；其他文件以附件 + `application/octet-stream` 下载，并带 `X-Content-Type-Options: nosniff`。
- API 与文件响应 `Cache-Control: no-store`；所有响应带 `Referrer-Policy: no-referrer`。
- 默认不信任 `X-Forwarded-For`；只有来自配置的 `trusted_proxies` CIDR 的连接才会被采信。
- 重启清空房间、无长期存储属于设计边界，不是可报告的安全漏洞。

其他说明见 [后端设计](docs/backend-design.md) 与 [API 契约](docs/api-contract.md)。

## 支持范围

安全修复面向 `main` 分支与最新 Release。报告旧版本问题前，请先确认是否已在最新版本中复现。
