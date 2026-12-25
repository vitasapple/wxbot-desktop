# wxbot 桌面客户端（Windows）

微信群关键词自动回复工具，基于 **Tauri v2 + Rust**，只支持 Windows。
界面提供：扫码登录二维码 + 「确认登录」按钮、关键词→回复规则列表（可增删改 / 启停）、机器人开关与运行日志。

底层复用开源项目 [agent-wechat](https://github.com/thisnick/agent-wechat) 的 `wx.exe`（微信协议 daemon，MIT 协议）：客户端启动时会自动在后台拉起它，通过本地 HTTP API（127.0.0.1:6174）完成登录、收消息、发消息。

## 使用步骤

1. 双击安装包安装并打开 wxbot（首次启动会自动拉起后台服务 `wx.exe serve`）。
2. 第 1 步卡片点 **获取登录二维码** → 手机微信扫码 → 手机上点「确认登录」→ 回到客户端点 **确认登录** 按钮。
3. 第 2 步卡片维护规则：关键词（多个用逗号分隔）、匹配方式（包含 / 完全相等 / 正则）、回复内容。
   首次启动自带一条示例规则：`天气 → 123`。
   回复内容支持占位符 `{keyword}`（命中的关键词）、`{sender}`（发送者 ID）。
4. 登录成功后机器人会自动启动（也可手动点 **启动机器人** / **停止**）。往机器人所在的微信群里发一条包含关键词的消息即可收到自动回复。

## 第一版的能力边界

- 只回复**群聊**（群 ID 以 `@chatroom` 结尾）里别人发来的文本消息和引用回复；不回复私聊、不回复自己发的消息。
- 同一个群 1.2 秒内最多回复一次，避免刷屏；同一条消息用消息 ID 做幂等键，不会重复回复。
- 规则列表里的动作只有「固定文本回复」。第二版接入外部接口时，只需扩展 `src-tauri/src/rules.rs` 的 `Rule`（增加动作类型/接口地址等）并在 `src-tauri/src/bot.rs` 的 `process_message` 里按动作分发。

## 数据存放位置

- 规则：`%APPDATA%\com.wxbot.desktop\rules.json`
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

推送到 `main` 分支或手动触发后，GitHub Actions（`.github/workflows/build.yml`）会自动在 `windows-latest` 上构建并上传产物：
- 安装包：`wxbot-windows-installer` artifact 里的 `wxbot_0.1.0_x64-setup.exe`（NSIS，当前用户安装）
- 免安装可执行文件：artifact 里的 `wxbot.exe`（需与同目录的 `wx.exe` 一起使用，安装包已包含）

## 目录结构

```
src/                      前端静态页面（index.html / style.css / app.js，纯原生 JS）
src-tauri/
  Cargo.toml
  tauri.conf.json         窗口、打包、externalBin（sidecar: binaries/wx）
  capabilities/default.json
  icons/                  应用图标（由 scripts/make_icons.py 生成）
  src/
    main.rs               入口
    lib.rs                Tauri 命令：总览、扫码登录、规则保存、机器人开关、日志
    daemon.rs             本地 daemon HTTP API 封装（鉴权 token 读取、JSON/二进制请求）
    rules.rs              规则数据结构、匹配/渲染、JSON 持久化
    bot.rs                机器人主循环：SSE 事件流 → 拉消息 → 匹配 → 调发送接口
scripts/
  fetch-wx.ps1            下载 wx.exe sidecar
  make_icons.py           生成图标（纯标准库）
.github/workflows/build.yml
```

## 说明

- `wx.exe` 是 agent-wechat 发布的外部二进制（SHA256 `0d99a04b27c46d0c62bef1747380aab7f67f6dc9795b7f2e193d12b1fcb323ee`），只负责登录与收发消息；关键词匹配、规则存储都在 Rust 客户端里完成。
- 客户端退出不会杀掉后台的 `wx.exe serve`，下次打开直接复用已登录会话。