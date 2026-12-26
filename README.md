# wxbot 桌面客户端（Windows）

微信群关键词自动回复工具，基于 **Tauri v2 + Rust**，只支持 Windows。
底层复用开源项目 [agent-wechat](https://github.com/thisnick/agent-wechat) 的 `wx.exe`（微信协议 daemon，MIT 协议）：客户端启动时会自动在后台拉起它，通过本地 HTTP API（127.0.0.1:6174）完成登录、收消息、发消息。

## 界面（v0.3.0）

动森风左右布局，默认窗口 880×600（可拉伸）：

- **左侧导航**：登录 / 任务表 / 固定回复 / 接口回复 / 设置，底部两个状态胶囊（daemon 在线、机器人运行状态）
- **登录**：展示登录二维码，手机确认后点「确认登录」；机器人启动/停止；运行日志
- **任务表**：内置关键词任务表 + 全部任务一览（关键词、类型、回复内容、开关），可「恢复默认任务」
- **固定回复**：关键词 → 文本 / 图片（可多条）/ 链接卡片 / 微信名片 / 语音 / 视频（包含 / 完全相等 / 正则，可启停、删除）
- **接口回复**：关键词 → 调用 HTTP 接口 → 把返回内容（文本或带 `type` 的 JSON 对象）作为回复
- **设置**：同一会话回复冷却秒数、仅回复群聊开关、版本与数据目录信息

## 回复类型（固定回复）

| 类型 | 怎么填 | 说明 |
|---|---|---|
| 📝 文本 | 回复内容 | 支持占位符 |
| 🖼️ 图片（可多条） | 文件路径或 http(s) 链接，**每行一个** | 每行都会单独发一条图片消息（最多一次 10 张左右较稳，按顺序发送）；单张 ≤ 25 MiB |
| 🔗 链接卡片 | 链接地址 + 卡片标题（必填），描述、封面图链接选填 | 发微信分享卡片，卡片文字用你填的，不会去抓网页 |
| 🪪 微信名片 | 联系人 ID | 填 `self` 表示机器人自己的名片，也可填 `wxid_xxx` 联系人、`gh_xxx` 公众号 |
| 🎤 语音 | 音频文件路径或链接 | wav / mp3 / m4a / aac / flac / ogg / opus / webm / caf / amr，daemon 会转成微信语音消息，≤ 25 MiB |
| 🎬 视频 | 视频文件路径或链接 | mp4 / mov / 3gp / 3g2 / mj2，≤ 512 MiB |

图片/语音/视频可以点「选择文件」直接选本机文件，也可以直接粘贴路径或 http(s) 链接（客户端会先下载再发给微信）。

## 内置关键词任务表

应用自带一套任务，随安装包发布、默认全部开启：机器人启动后，群里消息命中表里任意关键词就会自动回复（按任务表顺序匹配，命中第一条即停止）。

| 任务 | 关键词 | 类型 | 回复 |
|---|---|---|---|
| 帮助菜单 | 帮助、菜单 | 文本 | 关键词任务表菜单 |
| 天气（示例） | 天气 | 文本 | `123` |
| 群规 | 群规 | 文本 | 群规说明 |
| 打招呼 | 你好、hello | 文本 | 打招呼 |
| 官网链接 | 官网、项目地址 | 链接 | 项目 GitHub 地址卡片 |
| 我的名片 | 名片 | 名片 | `self`（机器人自己的微信名片） |

- 在「任务表」页可以单独关掉某个任务，或点「恢复默认任务」把内置任务全部还原为开启状态；用户自己加的任务不受影响。
- 内置任务的开关状态保存在 `rules.json`，其余文案跟随版本更新。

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
| 结果字段 | 接口返回 JSON 时用点号路径取值，如 `data.text`、`data.list.0.text`；留空则用整段响应（是带 `type` 的 JSON 对象时按类型发送） |
| 超时 | 1~30 秒，默认 8 秒 |
| 失败兜底回复 | 接口超时 / 非 2xx / 取不到字段时回复这句话；留空则不回复（只写错误日志） |

模板占位符（地址、请求体、固定回复里都可用）：

- `{keyword}` 命中的关键词
- `{text}` 去掉开头 @ 后的完整消息文本
- `{sender}` 发送者 ID
- `{group}` 当前会话 ID（群聊为 `xxx@chatroom`）

举例：关键词 `天气` → GET `https://api.example.com/weather?city={keyword}` → 结果字段 `data.text` → 接口返回 `{"data":{"text":"今天晴 26℃"}}` 时，群里自动回复「今天晴 26℃」。

### 接口返回多媒体

接口返回（或结果字段取到）的是一个 JSON 对象且带 `type` 字段时，可以指定回复类型：

| 返回示例 | 效果 |
|---|---|
| `{"type":"text","text":"今天晴 26℃"}` | 文本回复（`text` 也可写 `content`） |
| `{"type":"image","url":"https://.../a.jpg"}` | 发一张图片（`url` 也可写 `source` / `path`） |
| `{"type":"image","urls":["https://.../a.jpg","https://.../b.png"]}` | 按顺序发多张图片 |
| `{"type":"link","url":"https://...","title":"标题","description":"描述","thumbnailUrl":"https://..."}` | 分享链接卡片（`title` 可省，默认用 url） |
| `{"type":"card","contactId":"self"}` | 联系人名片（`contactId` 也可写 `contact_id`） |
| `{"type":"voice","url":"https://.../a.mp3"}` | 语音消息 |
| `{"type":"video","url":"https://.../a.mp4"}` | 视频消息 |

没有 `type` 的 JSON 对象 / 数组 / 普通字符串仍然按文本回复。

## 使用步骤

1. 双击安装包安装并打开 wxbot（首次启动会自动拉起后台的 `wx.exe serve`）。
2. 「登录」页点 **获取登录二维码** → 手机微信扫码 → 手机上点确认 → 回到客户端点 **确认登录**。
3. 「任务表」页查看内置关键词任务（默认全开），「固定回复」/「接口回复」页可再加自己的任务。
4. 登录成功后机器人自动启动（也可手动点 **启动机器人** / **停止**）。往机器人所在群里发命中关键词的消息即可收到回复。

## 行为说明

- 默认只回复**群聊**（开启「设置 → 只回复群聊」时）；关闭后私聊也回复。不回复自己发出的消息。
- 只处理文本消息（type=1）和引用回复（type=49 且 appMessageType=57）。
- 同一会话回复冷却由设置页控制（默认 1.2 秒，0 为不限制）；同一条消息用消息 ID 作幂等键，不会重复回复。
- 接口返回内容为空、非 2xx、超时、JSON 解析失败、找不到结果字段都会记入运行日志。
- 媒体发送走 daemon 的「上传 → 提交发送 → 轮询任务」流程，多张图片逐条发送、每条用独立幂等键；发送进度（上传中/发送中/失败原因）都会写进运行日志。
- 语音、视频需要 FFmpeg / FFprobe 转码：安装包已内置（`ffmpeg.exe`、`ffprobe.exe` 与 `wx.exe` 放在同一安装目录，启动 daemon 时会放到 PATH 最前面），无需另外安装。

## 数据存放位置

- 规则：`%APPDATA%\com.wxbot.desktop\rules.json`
- 设置：`%APPDATA%\com.wxbot.desktop\settings.json`
- 微信登录态 / 消息库：`%LOCALAPPDATA%\agent-wechat\`（由 wx.exe 维护）

## 开发与构建

依赖：Node.js 20+、Rust stable、WebView2（Windows 10/11 自带）。

```powershell
# 1. 下载 wx.exe（约 105MB）和 ffmpeg/ffprobe（用于语音/视频转码）到 src-tauri/binaries/，都不提交进仓库
./scripts/fetch-wx.ps1
./scripts/fetch-ffmpeg.ps1

# 2. 安装 Tauri CLI
npm install

# 3. 本地调试 / 打包（需本机有 Rust 工具链）
npx tauri dev
npx tauri build
```

推送到 `main` 分支或手动触发后，GitHub Actions（`.github/workflows/build.yml`）会自动构建并：
- 跑一遍 Rust 单元测试（`cargo test --lib`）
- 上传 artifact `wxbot-windows-installer`（单个安装包 `wxbot_0.3.0.exe`，已内置 `wx.exe` 和 `ffmpeg.exe` / `ffprobe.exe`）
- 把 `wxbot_0.3.0.exe` 挂到 Release `v0.3.0`（只需下载这一个文件）

## 目录结构

```
src/                      前端静态页面（index.html / style.css / app.js，纯原生 JS）
src-tauri/
  Cargo.toml
  tauri.conf.json         窗口（880×600）、打包、externalBin（sidecar: binaries/wx、ffmpeg、ffprobe）
  capabilities/default.json
  icons/                  应用图标（由 scripts/make_icons.py 生成）
  src/
    main.rs               入口
    lib.rs                Tauri 命令：总览、扫码登录、规则保存、设置、机器人开关、日志、关于
    daemon.rs             本地 daemon HTTP API 封装（鉴权 token 读取、JSON/二进制请求、媒体上传）
    rules.rs              规则数据结构（固定文本/图片/语音/视频/链接/名片 + 接口）、匹配、模板渲染、JSON 路径取值、持久化
    builtin.rs            内置关键词任务表（默认任务定义、合并与恢复默认）
    settings.rs           设置（冷却毫秒、仅群聊）读写
    bot.rs                机器人主循环：SSE 事件流 → 拉消息 → 匹配 → 固定回复 / 调接口 → 发送（文本/链接/名片/媒体，多图逐条）
scripts/
  fetch-wx.ps1            下载 wx.exe sidecar
  fetch-ffmpeg.ps1        下载 ffmpeg / ffprobe sidecar（语音、视频发送转码用）
  make_icons.py           生成图标（纯标准库）
.github/workflows/build.yml
```

## 说明

- `wx.exe` 是 agent-wechat 发布的外部二进制（SHA256 `0d99a04b27c46d0c62bef1747380aab7f67f6dc9795b7f2e193d12b1fcb323ee`），只负责登录与收发消息；关键词匹配、规则存储、接口调用都在 Rust 客户端里完成。
- 客户端退出不会杀掉后台的 `wx.exe serve`，下次打开直接复用已登录会话。