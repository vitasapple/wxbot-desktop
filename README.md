# wxbot 桌面客户端（Windows）

微信群关键词自动回复工具，基于 **Tauri v2 + Rust**，只支持 Windows。
底层复用开源项目 [agent-wechat](https://github.com/thisnick/agent-wechat) 的 `wx.exe`（微信协议 daemon，MIT 协议）：客户端启动时会自动在后台拉起它，通过本地 HTTP API（127.0.0.1:6174）完成登录、收消息、发消息。

## 界面（v0.6.0）

动森风左右布局，默认窗口 880×600（可拉伸）：

- **左侧导航**：登录 / 任务表 / 固定回复 / 接口回复 / 教程 / 设置，底部两个状态胶囊（daemon 在线、机器人运行状态）
- **登录**：展示登录二维码，手机确认后点「确认登录」；机器人启动/停止；运行日志
- **任务表**：只看内置关键词任务表（关键词、类型、回复内容、开关），可「恢复默认任务」
- **固定回复**：关键词 → 文本 / 图片（可多条）/ 链接卡片 / 微信名片 / 合并转发（折叠消息）（包含 / 完全相等 / 正则，可启停、删除）；页面底部「已保存的素材」可查看、删除私聊保存的聊天记录卡片
- **接口回复**：关键词 → 调用 HTTP 接口 → 把返回内容（文本或带 `type` 的 JSON 对象）作为回复
- **教程**：内置软件使用教程（快速上手四步、各页面说明、回复类型与占位符、接口返回格式、内置任务表、常见问题）
- **设置**：同一会话回复冷却秒数、仅回复群聊开关、版本与数据目录信息

> v0.4.0 起移除了语音 / 视频回复（它们需要内置 FFmpeg / FFprobe，安装包会膨胀到 120MB+，且不是高频功能）。现在安装包只内置 `wx.exe`，体积回到约 25MB；文本 / 图片（多条）/ 链接卡片 / 微信名片 / 合并转发（折叠消息）、接口回复、内置任务表全部保留。
>
> v0.5.0 起安装包内置 NSIS 钩子：安装 / 卸载前自动结束正在运行的旧版 `wxbot.exe` 和常驻的 `wx.exe`，修复覆盖安装时报 `Error opening file for writing: ...\AppData\Local\wxbot\wx.exe` 的问题（旧版安装包遇到此报错时，手动在任务管理器结束 `wx.exe` 后点「重试」即可）。
>
> v0.6.0 起合并转发（折叠消息）改为「私聊引用卡片 + `存%名称` 保存素材 → 群里发关键词原样转发」，不再需要填会话 ID / 消息 ID；原来的「按来源会话 / 关键词自动打包」模式已移除。

## 回复类型（固定回复）

| 类型 | 怎么填 | 说明 |
|---|---|---|
| 📝 文本 | 回复内容 | 支持占位符 |
| 🖼️ 图片（可多条） | 文件路径或 http(s) 链接，**每行一个** | 每行都会单独发一条图片消息（最多一次 10 张左右较稳，按顺序发送）；单张 ≤ 25 MiB |
| 🔗 链接卡片 | 链接地址 + 卡片标题（必填），描述、封面图链接选填 | 发微信分享卡片，卡片文字用你填的，不会去抓网页 |
| 🪪 微信名片 | 联系人 ID | 填 `self` 表示机器人自己的名片，也可填 `wxid_xxx` 联系人、`gh_xxx` 公众号 |
| 📨 合并转发（折叠消息） | 素材名称（对应私聊 `存%名称` 保存的卡片） | 把保存的聊天记录卡片原样转发到群里，微信里折叠成一条，点开是完整多条。素材只能由管理员**私聊机器人**、**引用**一张收到的聊天记录卡片并发送 `存%名称` 来保存（分隔符是 `%`，名称不能带空格，最多 32 个字）；`删%名称` 或软件里点删除即可移除。同名再存一次就是覆盖更新 |

图片可以点「选择文件」直接选本机图片，也可以直接粘贴路径或 http(s) 链接（客户端会先下载再发给微信）。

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

| 任务表 | 固定回复 |
|---|---|
| ![任务表](docs/screenshots/tasks.png) | ![固定回复](docs/screenshots/static.png) |

| 接口回复 | 教程 |
|---|---|
| ![接口回复](docs/screenshots/api.png) | ![教程](docs/screenshots/tutorial.png) |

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
| `{"type":"forward","alias":"资料"}` | 转发已保存的素材卡片（折叠消息），`type` 也可写 `chat_history` / `combine`，`alias` 也可写 `name` |

没有 `type` 的 JSON 对象 / 数组 / 普通字符串仍然按文本回复；`type` 为 `voice` / `video` 等不支持的类型会按失败处理并记入日志（v0.4.0 起不再支持语音 / 视频）。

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
- 图片发送走 daemon 的「上传 → 提交发送 → 轮询任务」流程，多张图片逐条发送、每条用独立幂等键；发送进度（上传中/发送中/失败原因）都会写进运行日志。
- 合并转发：群里命中关键词后，按素材名找到私聊保存的那张聊天记录卡片，走 daemon 的 `POST /v1/accounts/{a}/forwards`（`mode: "separate"`，单条消息）+ 轮询 `account-operations` 原样转发；素材不存在时报错并写进日志。
- 素材管理指令只认**私聊**：`存%名称`（必须**引用**一条聊天记录卡片，49/19）保存/覆盖素材，`删%名称` 删除素材；第一个成功保存素材的人自动成为管理员（记在 `materials.json` 的 `admin`），之后只有他发的指令有效，其他人发的会被忽略并记日志。指令不走关键词回复、不受「只回复群聊」和冷却限制，机器人会私聊回一条回执。
- 素材数据：`%APPDATA%\com.wxbot.desktop\materials.json`（名称、卡片消息 ID、标题、条数、预览、保存时间、管理员）。

## 数据存放位置

- 规则：`%APPDATA%\com.wxbot.desktop\rules.json`
- 素材（私聊保存的聊天记录卡片）：`%APPDATA%\com.wxbot.desktop\materials.json`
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
- 跑一遍 Rust 单元测试（`cargo test --lib`）
- 上传 artifact `wxbot-windows-installer`（单个安装包 `wxbot_0.6.0.exe`，已内置 `wx.exe`）
- 把 `wxbot_0.6.0.exe` 挂到 Release `v0.6.0`（只需下载这一个文件）

## 目录结构

```
src/                      前端静态页面（index.html / style.css / app.js，纯原生 JS）
src-tauri/
  Cargo.toml
  tauri.conf.json         窗口（880×600）、打包、externalBin（sidecar: binaries/wx）
  capabilities/default.json
  windows/hooks.nsh       安装 / 卸载钩子：先 taskkill 掉常驻的 wx.exe，再覆盖文件
  icons/                  应用图标（由 scripts/make_icons.py 生成）
  src/
    main.rs               入口
    lib.rs                Tauri 命令：总览、扫码登录、规则保存、设置、机器人开关、日志、关于
    daemon.rs             本地 daemon HTTP API 封装（鉴权 token 读取、JSON/二进制请求、媒体上传）
    rules.rs              规则数据结构（固定文本/图片/链接/名片/合并转发 + 接口）、匹配、模板渲染、JSON 路径取值、持久化
    materials.rs          聊天记录素材存储（materials.json：名称 → 卡片消息 ID，管理员 wxid）
    builtin.rs            内置关键词任务表（默认任务定义、合并与恢复默认）
    settings.rs           设置（冷却毫秒、仅群聊）读写
    bot.rs                机器人主循环：SSE 事件流 → 拉消息 → 匹配 → 固定回复 / 调接口 → 发送（文本/图片/链接/名片/合并转发，多图逐条）
scripts/
  fetch-wx.ps1            下载 wx.exe sidecar
  make_icons.py           生成图标（纯标准库）
.github/workflows/build.yml
```

## 说明

- `wx.exe` 是 agent-wechat 发布的外部二进制（SHA256 `0d99a04b27c46d0c62bef1747380aab7f67f6dc9795b7f2e193d12b1fcb323ee`），只负责登录与收发消息；关键词匹配、规则存储、接口调用都在 Rust 客户端里完成。
- 客户端退出不会杀掉后台的 `wx.exe serve`，下次打开直接复用已登录会话；覆盖安装新版本时由安装包钩子先结束它，不用手动去任务管理器杀进程。