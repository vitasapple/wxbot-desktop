# wxbot 桌面客户端（Windows）

微信群关键词自动回复工具，基于 **Tauri v2 + Rust**，只支持 Windows。
底层复用开源项目 [agent-wechat](https://github.com/thisnick/agent-wechat) 的 `wx.exe`（微信协议 daemon，MIT 协议）：客户端启动时会自动在后台拉起它，通过本地 HTTP API（127.0.0.1:6174）完成登录、收消息、发消息。

## 界面（v0.2.0）

动森风左右布局，默认窗口 880×600（可拉伸）：

- **左侧导航**：登录 / 固定回复 / 接口回复 / 设置，底部两个状态胶囊（daemon 在线、机器人运行状态）
- **登录**：展示登录二维码，手机确认后点「确认登录」；机器人启动/停止；运行日志
- **固定回复**：关键词 → 固定文本（包含 / 完全相等 / 正则，可启停、删除）
- **接口回复**：关键词 → 调用 HTTP 接口 → 把返回内容作为回复
- **设置**：同一会话回复冷却秒数、仅回复群聊开关、版本与数据目录信息

### 界面预览

| 登录（已登录） | 扫码登录 |
|---|---|
| ![登录](docs/screenshots/login.png) | ![扫码](docs/screenshots/qr.png) |

| 固定回复 | 接口回复 |
|---|---|
| ![固定回复](docs/screenshots/static.png) | ![接口回复](docs/screenshots/api.png) |

![设置](docs/screenshots/settings.png)

## 接口回复规则怎么配

| 字段 | 说明 |
|---|---|
| 关键词 / 匹配方式 | 与固定回复一致；命中第一条启用的规则即触发（固定回复、接口回复按列表顺序统一匹配） |
| 接口地址 | 以 `http://` 或 `https://` 开头，支持占位符，如 `https://api.example.com/weather?city={keyword}` |
| 方法 | `GET` / `POST` |
| 请求体模板 | POST 时发送。渲染后是合法 JSON 就按 `application/json` 发，否则按纯文本发；留空则不带请求体 |
| 结果字段 | 接口返回 JSON 时用点号路径取值，如 `data.text`、`data.list.0.text`；留空则把整段响应文本作为回复 |
| 超时 | 1~30 秒，默认 8 秒 |
| 失败兜底回复 | 接口超时 / 非 2xx / 取不到字段时回复这句话；留空则不回复（只写错误日志） |

模板占位符（地址、请求体、固定回复里都可用）：

- `{keyword}` 命中的关键词
- `{text}` 去掉开头 @ 后的完整消息文本
- `{sender}` 发送者 ID
- `{group}` 当前会话 ID（群聊为 `xxx@chatroom`）

举例：关键词 `天气` → GET `https://api.example.com/weather?city={keyword}` → 结果字段 `data.text` → 接口返回 `{"data":{"text":"今天晴 26℃"}}` 时，群里自动回复「今天晴 26℃」。

## 使用步骤

1. 双击安装包安装并打开 wxbot（首次启动会自动拉起后台的 `wx.exe serve`）。
2. 「登录」页点 **获取登录二维码** → 手机微信扫码 → 手机上点确认 → 回到客户端点 **确认登录**。
3. 「固定回复」/「接口回复」页维护规则；首次启动自带示例 `天气 → 123`。
4. 登录成功后机器人自动启动（也可手动点 **启动机器人** / **停止**）。往机器人所在群里发命中关键词的消息即可收到回复。

## 行为说明

- 默认只回复**群聊**（开启「设置 → 只回复群聊」时）；关闭后私聊也回复。不回复自己发出的消息。
- 只处理文本消息（type=1）和引用回复（type=49 且 appMessageType=57）。
- 同一会话回复冷却由设置页控制（默认 1.2 秒，0 为不限制）；同一条消息用消息 ID 作幂等键，不会重复回复。
- 接口返回内容为空、非 2xx、超时、JSON 解析失败、找不到结果字段都会记入运行日志。

## 数据存放位置

- 规则：`%APPDATA%\com.wxbot.desktop\rules.json`
- 设置：`%APPDATA%\com.wxbot.desktop\settings.json`
- 微信登录态 / 消息库：`%LOCALAPPDATA%\agent-wechat\`（由 wx.exe 维护）

## 开发与构建

依赖：Node.js 20+、Rust stable、WebView2（Windows 10/11 自带）。

```powershell
# 1. 下载 wx.exe（约 105MB，不提交进仓库）到 src-tauri/binaries/
./scripts/fetch-wx.ps1

# 2. 安装 Tauri CLI
npm install

# 3. 本地调试 / 打包（需本机有 Rust 工具链）
npx tauri dev
npx tauri build
```

推送到 `main` 分支或手动触发后，GitHub Actions（`.github/workflows/build.yml`）会自动构建并：
- 上传 artifact `wxbot-windows-installer`（单个安装包 `wxbot_0.2.0.exe`，已内置 `wx.exe` 后台程序）
- 把 `wxbot_0.2.0.exe` 挂到 Release `v0.2.0`（只需下载这一个文件）

## 目录结构

```
src/                      前端静态页面（index.html / style.css / app.js，纯原生 JS）
src-tauri/
  Cargo.toml
  tauri.conf.json         窗口（880×600）、打包、externalBin（sidecar: binaries/wx）
  capabilities/default.json
  icons/                  应用图标（由 scripts/make_icons.py 生成）
  src/
    main.rs               入口
    lib.rs                Tauri 命令：总览、扫码登录、规则保存、设置、机器人开关、日志、关于
    daemon.rs             本地 daemon HTTP API 封装（鉴权 token 读取、JSON/二进制请求）
    rules.rs              规则数据结构（固定/接口）、匹配、模板渲染、JSON 路径取值、持久化
    settings.rs           设置（冷却毫秒、仅群聊）读写
    bot.rs                机器人主循环：SSE 事件流 → 拉消息 → 匹配 → 固定回复 / 调接口 → 发送
scripts/
  fetch-wx.ps1            下载 wx.exe sidecar
  make_icons.py           生成图标（纯标准库）
.github/workflows/build.yml
```

## 说明

- `wx.exe` 是 agent-wechat 发布的外部二进制（SHA256 `0d99a04b27c46d0c62bef1747380aab7f67f6dc9795b7f2e193d12b1fcb323ee`），只负责登录与收发消息；关键词匹配、规则存储、接口调用都在 Rust 客户端里完成。
- 客户端退出不会杀掉后台的 `wx.exe serve`，下次打开直接复用已登录会话。