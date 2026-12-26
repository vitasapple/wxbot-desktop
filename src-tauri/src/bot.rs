//! 机器人主循环：消费 daemon 的 SSE 事件流（message.committed），
//! 拉取消息 → 匹配规则 → 生成回复（文本 / 图片 / 链接 / 名片 / 语音 / 视频）→ 调用 daemon 发送。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::daemon::{enc, Daemon};
use crate::rules::{
    is_http_url, reply_type_label, render_template, strip_leading_mentions, value_at_path, ApiConfig,
    RenderCtx, Rule,
};
use crate::AppState;

/// 写一条运行日志：进内存缓冲（面板回填）+ 通过事件实时推给前端。
pub fn log(app: &AppHandle, text: impl Into<String>) {
    let text = text.into();
    if let Some(state) = app.try_state::<AppState>() {
        state.push_log(text.clone());
    }
    let _ = app.emit("bot-log", json!({ "text": text }));
}

/// 机器人主任务：带游标重连的事件流循环。
pub async fn run(app: AppHandle, daemon: Daemon, account: String, stop: Arc<AtomicBool>) {
    let mut cursor: Option<String> = None;
    let mut backoff = 2u64;
    while !stop.load(Ordering::Relaxed) {
        match stream_once(&app, &daemon, &account, &mut cursor, &stop).await {
            Ok(()) => {
                backoff = 2;
            }
            Err(err) => {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                log(&app, format!("事件流断开：{err}；{backoff} 秒后重连"));
                tokio::time::sleep(Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(30);
            }
        }
    }
    // 收尾：只有当前登记的 stop 还是自己时，才把状态置回未运行
    if let Some(state) = app.try_state::<AppState>() {
        let mut guard = state.bot.lock().unwrap();
        if let Some(current) = &guard.stop {
            if Arc::ptr_eq(current, &stop) {
                guard.running = false;
                guard.stop = None;
            }
        }
    }
    let _ = app.emit("bot-status", json!({ "running": false }));
}

/// 保持一条 SSE 连接，直到断开、出错或收到停止信号。
/// 首次连接用 newest=true 只看新消息；断线重连时带 after=<cursor> 补发漏掉的事件。
async fn stream_once(
    app: &AppHandle,
    daemon: &Daemon,
    account: &str,
    cursor: &mut Option<String>,
    stop: &Arc<AtomicBool>,
) -> Result<(), String> {
    let token = daemon.token()?;
    let query = match cursor.as_deref() {
        Some(c) if !c.is_empty() => format!("after={}", enc(c)),
        _ => "newest=true".to_string(),
    };
    let url = format!(
        "{}/v1/accounts/{}/events/stream?{}",
        daemon.base.trim_end_matches('/'),
        enc(account),
        query
    );
    let resp = daemon
        .http
        .get(&url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "text/event-stream")
        .send()
        .await
        .map_err(|e| format!("连接事件流失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("事件流返回 HTTP {}", resp.status().as_u16()));
    }
    let mut stream = Box::pin(resp.bytes_stream());
    let mut buf: Vec<u8> = Vec::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        // 用 select 给 next() 加 400ms 超时，好及时响应停止信号
        let next = tokio::select! {
            v = stream.next() => v,
            _ = tokio::time::sleep(Duration::from_millis(400)) => { continue; }
        };
        let Some(chunk) = next else {
            // 服务端正常关闭，交给外层重连
            return Ok(());
        };
        let chunk = chunk.map_err(|e| format!("读取事件流失败：{e}"))?;
        buf.extend_from_slice(&chunk);
        while let Some((end, total)) = find_block_end(&buf) {
            let block = String::from_utf8_lossy(&buf[..end]).to_string();
            buf.drain(..total);
            handle_block(app, daemon, account, &block, cursor).await;
        }
        if buf.len() > 2_000_000 {
            buf.clear();
        }
    }
}

/// 在缓冲区里找 SSE 事件块结束位置：返回 (内容结尾下标, 含分隔符的总长度)。
fn find_block_end(buf: &[u8]) -> Option<(usize, usize)> {
    let n = buf.len();
    let mut i = 0;
    while i + 1 < n {
        if buf[i] == b'\n' {
            if buf[i + 1] == b'\n' {
                return Some((i, i + 2));
            }
            if i + 2 < n && buf[i + 1] == b'\r' && buf[i + 2] == b'\n' {
                return Some((i, i + 3));
            }
        }
        i += 1;
    }
    None
}

/// 解析单个 SSE 事件块（data: {...}），更新游标并分发。
async fn handle_block(
    app: &AppHandle,
    daemon: &Daemon,
    account: &str,
    block: &str,
    cursor: &mut Option<String>,
) {
    let mut data = String::new();
    for line in block.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(rest.trim_start());
        }
    }
    if data.is_empty() {
        return;
    }
    let Ok(evt) = serde_json::from_str::<Value>(&data) else {
        return;
    };
    let kind = evt.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    if kind == "message.committed" {
        if let Some(mid) = evt.pointer("/data/messageId").and_then(|v| v.as_str()) {
            process_message(app, daemon, account, mid).await;
        }
    }
    if let Some(c) = evt.get("cursor") {
        let s = match c {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if !s.is_empty() {
            *cursor = Some(s);
        }
    }
}

// ---------------------------------------------------------------------------
// 回复内容（发送计划）
// ---------------------------------------------------------------------------

/// 一条要发出去的回复：文本 / 链接卡片 / 名片 / 媒体（图片可多条）。
#[derive(Clone, Debug, PartialEq)]
pub enum Outgoing {
    Text(String),
    Link {
        url: String,
        title: String,
        description: String,
        thumbnail_url: String,
    },
    Card {
        contact_id: String,
    },
    Media {
        /// image / voice / video
        kind: String,
        /// 每条一个来源：本地文件路径或 http(s) 链接
        sources: Vec<String>,
    },
}

/// 固定回复规则 → 实际要发的内容（渲染占位符）。
fn plan_static(rule: &Rule, ctx: &RenderCtx<'_>) -> Option<Outgoing> {
    let rt = rule.reply_type.trim();
    let rt = if rt.is_empty() { "text" } else { rt };
    match rt {
        "image" | "voice" | "video" => {
            let rendered = render_template(rule.media.source.trim(), ctx);
            let sources: Vec<String> = rendered
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            if sources.is_empty() {
                None
            } else {
                Some(Outgoing::Media {
                    kind: rt.to_string(),
                    sources,
                })
            }
        }
        "link" => {
            let url = render_template(rule.link.url.trim(), ctx).trim().to_string();
            if url.is_empty() {
                return None;
            }
            let title = render_template(rule.link.title.trim(), ctx).trim().to_string();
            Some(Outgoing::Link {
                title: if title.is_empty() { url.clone() } else { title },
                url,
                description: render_template(rule.link.description.trim(), ctx).trim().to_string(),
                thumbnail_url: render_template(rule.link.thumbnail_url.trim(), ctx).trim().to_string(),
            })
        }
        "card" => {
            let contact_id = render_template(rule.card.contact_id.trim(), ctx).trim().to_string();
            if contact_id.is_empty() {
                None
            } else {
                Some(Outgoing::Card { contact_id })
            }
        }
        _ => {
            let rendered = render_template(rule.reply.trim(), ctx).trim().to_string();
            if rendered.is_empty() {
                None
            } else {
                Some(Outgoing::Text(rendered))
            }
        }
    }
}

/// 把接口返回的 JSON 值解析成回复内容：
/// - 字符串/数字等 → 文本回复；
/// - 对象带 `type` 字段 → 按类型回复：
///   `{"type":"image","url":"..."}`、`{"type":"image","urls":["...","..."]}`、
///   `{"type":"voice","url":"..."}`、`{"type":"video","url":"..."}`、
///   `{"type":"link","url":"...","title":"...","description":"...","thumbnailUrl":"..."}`、
///   `{"type":"card","contactId":"self"}`、`{"type":"text","text":"..."}`
/// - 其他对象/数组 → 把 JSON 文本当回复。
fn outgoing_from_value(v: &Value) -> Option<Outgoing> {
    let s = |key: &str| -> String {
        match v.get(key) {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        }
    };
    match v {
        Value::Null => None,
        Value::String(text) => {
            let t = text.trim();
            if t.is_empty() {
                None
            } else {
                Some(Outgoing::Text(t.to_string()))
            }
        }
        Value::Number(n) => Some(Outgoing::Text(n.to_string())),
        Value::Bool(b) => Some(Outgoing::Text(b.to_string())),
        Value::Array(_) => Some(Outgoing::Text(v.to_string())),
        Value::Object(_) => {
            let kind = {
                let a = s("type");
                if a.is_empty() { s("kind") } else { a }
            }
            .to_lowercase();
            match kind.as_str() {
                "image" | "voice" | "video" => {
                    let mut sources: Vec<String> = Vec::new();
                    if let Some(Value::Array(list)) = v.get("urls").or_else(|| v.get("sources")) {
                        for item in list {
                            if let Some(x) = item.as_str() {
                                let t = x.trim();
                                if !t.is_empty() {
                                    sources.push(t.to_string());
                                }
                            }
                        }
                    }
                    if sources.is_empty() {
                        let mut one = s("url");
                        if one.is_empty() {
                            one = s("source");
                        }
                        if one.is_empty() {
                            one = s("path");
                        }
                        if !one.is_empty() {
                            sources.push(one);
                        }
                    }
                    if sources.is_empty() {
                        None
                    } else {
                        Some(Outgoing::Media { kind, sources })
                    }
                }
                "link" => {
                    let url = s("url");
                    if url.is_empty() {
                        return None;
                    }
                    let title = {
                        let t = s("title");
                        if t.is_empty() { url.clone() } else { t }
                    };
                    let mut thumbnail_url = s("thumbnailUrl");
                    if thumbnail_url.is_empty() {
                        thumbnail_url = s("thumbnail_url");
                    }
                    Some(Outgoing::Link {
                        url,
                        title,
                        description: s("description"),
                        thumbnail_url,
                    })
                }
                "card" | "contact_card" => {
                    let mut contact_id = s("contactId");
                    if contact_id.is_empty() {
                        contact_id = s("contact_id");
                    }
                    if contact_id.is_empty() {
                        None
                    } else {
                        Some(Outgoing::Card { contact_id })
                    }
                }
                "text" => {
                    let mut t = s("text");
                    if t.is_empty() {
                        t = s("content");
                    }
                    if t.is_empty() {
                        None
                    } else {
                        Some(Outgoing::Text(t))
                    }
                }
                _ => Some(Outgoing::Text(v.to_string())),
            }
        }
    }
}

/// 日志里对一条回复的简短描述。
fn brief_of(out: &Outgoing) -> String {
    match out {
        Outgoing::Text(t) => t.chars().take(60).collect(),
        Outgoing::Link { title, url, .. } => format!("链接「{title}」{url}"),
        Outgoing::Card { contact_id } => format!("名片 {contact_id}"),
        Outgoing::Media { kind, sources } => {
            let label = reply_type_label(kind);
            let first: String = sources[0].chars().take(60).collect();
            if sources.len() > 1 {
                format!("{label} × {}（{first} 等）", sources.len())
            } else {
                format!("{label} {first}")
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 处理消息
// ---------------------------------------------------------------------------

/// 处理一条新入库的消息：过滤 → 匹配规则 → 生成回复（固定 / 调接口）→ 发送。
async fn process_message(app: &AppHandle, daemon: &Daemon, account: &str, mid: &str) {
    let msg = match daemon
        .get_json(&format!("/v1/accounts/{}/messages/{}", enc(account), enc(mid)))
        .await
    {
        Ok(v) => v,
        Err(e) => {
            log(app, format!("拉取消息失败：{e}"));
            return;
        }
    };
    // 只处理别人发来的消息
    if msg.get("direction").and_then(|v| v.as_str()) != Some("incoming") {
        return;
    }
    // 只处理文本消息（type=1）和引用回复（type=49 且 appMessageType=57）
    let msg_type = msg.get("type").and_then(|v| v.as_i64()).unwrap_or(0);
    let app_type = msg.get("appMessageType").and_then(|v| v.as_i64()).unwrap_or(0);
    if !(msg_type == 1 || (msg_type == 49 && app_type == 57)) {
        return;
    }
    let body = msg.get("body").and_then(|v| v.as_str()).unwrap_or("");
    let text = strip_leading_mentions(body);
    if text.is_empty() {
        return;
    }
    let thread = msg.get("threadId").and_then(|v| v.as_str()).unwrap_or("");
    if thread.is_empty() {
        return;
    }
    let sender = msg.get("senderId").and_then(|v| v.as_str()).unwrap_or("").to_string();

    // 设置 + 规则匹配（用大括号限定 state 的作用域，避免跨 await 持有）
    let (settings, matched) = {
        let state = app.state::<AppState>();
        let settings = state.settings.lock().unwrap().clone();
        let rules = state.rules.lock().unwrap().clone();
        let mut hit: Option<(Rule, String)> = None;
        for rule in &rules {
            if let Some(keyword) = rule.matches(&text) {
                hit = Some((rule.clone(), keyword));
                break;
            }
        }
        (settings, hit)
    };

    // 是否群聊：微信群 ID 以 @chatroom 结尾
    let is_group = thread.ends_with("@chatroom");
    if settings.group_only && !is_group {
        return;
    }

    let Some((rule, keyword)) = matched else {
        return;
    };

    // 同一个会话的回复冷却，避免刷屏
    if settings.cooldown_ms > 0 {
        let state = app.state::<AppState>();
        let now = Instant::now();
        let mut last = state.last_reply.lock().unwrap();
        if let Some(prev) = last.get(thread) {
            if now.duration_since(*prev) < Duration::from_millis(settings.cooldown_ms) {
                return;
            }
        }
        last.insert(thread.to_string(), now);
        // 内存里最多记 500 个会话
        if last.len() > 500 {
            last.clear();
        }
    }

    let ctx = RenderCtx {
        keyword: &keyword,
        text: &text,
        sender: &sender,
        group: thread,
    };

    // 生成回复：固定内容（文本/图片/链接/名片/语音/视频）或 调接口
    let is_api = rule.action == "api";
    let reply: Option<Outgoing> = if is_api {
        match call_api(&daemon.http, &rule.api, &ctx).await {
            Ok(out) => Some(out),
            Err(e) => {
                log(app, format!("接口调用失败（关键词「{keyword}」）：{e}"));
                let fallback = rule.api.fallback.trim().to_string();
                if fallback.is_empty() {
                    None
                } else {
                    Some(Outgoing::Text(fallback))
                }
            }
        }
    } else {
        plan_static(&rule, &ctx)
    };
    let Some(reply) = reply else {
        return;
    };

    if let Outgoing::Media { kind, sources } = &reply {
        if sources.len() > 1 || kind != "image" {
            log(
                app,
                format!(
                    "命中关键词「{keyword}」→ 正在发送{}（共 {} 条），请稍候…",
                    reply_type_label(kind),
                    sources.len()
                ),
            );
        } else {
            log(app, format!("命中关键词「{keyword}」→ 正在发送图片…"));
        }
    }

    let result = send_outgoing(&daemon, account, thread, mid, &reply).await;

    let state = app.state::<AppState>();
    match result {
        Ok(()) => {
            {
                let mut bot = state.bot.lock().unwrap();
                bot.handled += 1;
            }
            let shown = brief_of(&reply);
            let via = if is_api { "接口" } else { "固定" };
            log(app, format!("命中关键词「{keyword}」→ 已回复（{via}）：{shown}"));
        }
        Err(e) => {
            {
                let mut bot = state.bot.lock().unwrap();
                bot.last_error = e.clone();
            }
            log(app, format!("命中关键词「{keyword}」但回复失败：{e}"));
        }
    }
}

// ---------------------------------------------------------------------------
// 发送
// ---------------------------------------------------------------------------

/// 按回复内容调用 daemon 的发送接口（媒体类会先上传再发送，并等待微信确认）。
async fn send_outgoing(
    daemon: &Daemon,
    account: &str,
    thread: &str,
    mid: &str,
    out: &Outgoing,
) -> Result<(), String> {
    let sends_path = format!("/v1/accounts/{}/sends", enc(account));
    // 幂等键用消息 ID：同一条消息即使重复处理也不会发出两条
    let idem = format!("wxbot-{}", mid);

    match out {
        Outgoing::Text(text) => {
            let body = json!({ "threadId": thread, "text": text });
            daemon.post_json(&sends_path, &body, Some(idem.as_str())).await.map(|_| ())
        }
        Outgoing::Link {
            url,
            title,
            description,
            thumbnail_url,
        } => {
            let mut body = serde_json::Map::new();
            body.insert("kind".to_string(), json!("share"));
            body.insert("threadId".to_string(), json!(thread));
            body.insert("url".to_string(), json!(url));
            body.insert("title".to_string(), json!(title));
            if !description.is_empty() {
                body.insert("description".to_string(), json!(description));
            }
            if !thumbnail_url.is_empty() {
                body.insert("thumbnailUrl".to_string(), json!(thumbnail_url));
            }
            daemon
                .post_json(&sends_path, &Value::Object(body), Some(idem.as_str()))
                .await
                .map(|_| ())
        }
        Outgoing::Card { contact_id } => {
            let body = json!({ "kind": "contact_card", "threadId": thread, "contactId": contact_id });
            daemon.post_json(&sends_path, &body, Some(idem.as_str())).await.map(|_| ())
        }
        Outgoing::Media { kind, sources } => {
            let total = sources.len();
            let mut ok_count = 0usize;
            let mut errors: Vec<String> = Vec::new();
            for (i, source) in sources.iter().enumerate() {
                // 多条媒体（如多张图片）：每条用独立幂等键，保证每条都能发出去、重试又不重复
                let key = if total > 1 {
                    format!("{idem}-{}", i + 1)
                } else {
                    idem.clone()
                };
                match send_one_media(daemon, account, thread, &sends_path, &key, kind, source).await {
                    Ok(()) => ok_count += 1,
                    Err(e) => {
                        let label = reply_type_label(kind);
                        if total > 1 {
                            errors.push(format!("第 {} 个{label}：{e}", i + 1));
                        } else {
                            errors.push(e);
                        }
                    }
                }
            }
            if errors.is_empty() {
                Ok(())
            } else if ok_count > 0 {
                Err(format!("部分发送成功（{ok_count}/{total}）：{}", errors.join("；")))
            } else {
                Err(errors.join("；"))
            }
        }
    }
}

/// 发送一条媒体（图片/语音/视频）：读取本地文件或下载链接 → 上传 → 提交发送 → 轮询发送任务。
async fn send_one_media(
    daemon: &Daemon,
    account: &str,
    thread: &str,
    sends_path: &str,
    idem: &str,
    kind: &str,
    source: &str,
) -> Result<(), String> {
    let (file_name, bytes) = load_media_source(&daemon.http, kind, source).await?;
    let mime = guess_mime(kind, &file_name);
    let source_id = daemon.upload_bytes(account, &file_name, mime, bytes).await?;
    let body = json!({ "kind": kind, "threadId": thread, "sourceId": source_id });
    let resp = daemon.post_json(sends_path, &body, Some(idem)).await?;
    if let Some(job_id) = resp.get("id").and_then(|v| v.as_str()) {
        if job_id.starts_with("job_") {
            wait_media_job(daemon, account, job_id).await?;
        }
    }
    Ok(())
}

/// 轮询媒体发送任务（`GET /media-jobs/{id}`），直到微信接受或失败。
async fn wait_media_job(daemon: &Daemon, account: &str, job_id: &str) -> Result<(), String> {
    let path = format!("/v1/accounts/{}/media-jobs/{}", enc(account), enc(job_id));
    for _ in 0..120 {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let job = match daemon.get_json(&path).await {
            Ok(v) => v,
            Err(e) => return Err(format!("查询发送进度失败：{e}")),
        };
        let state = job.get("state").and_then(|v| v.as_str()).unwrap_or("");
        match state {
            "accepted" | "available" => return Ok(()),
            "failed" | "cancelled" | "expired" | "unsupported" | "needs_review" | "partial" => {
                let reason = job
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("");
                let phase = job.get("phase").and_then(|v| v.as_str()).unwrap_or("");
                return Err(format!(
                    "微信没有接受这条消息（{state}{}）",
                    if reason.is_empty() {
                        if phase.is_empty() {
                            String::new()
                        } else {
                            format!("，阶段 {phase}")
                        }
                    } else {
                        format!("：{reason}")
                    }
                ));
            }
            _ => continue,
        }
    }
    Err("发送超时：后台还在处理这条消息".to_string())
}

/// 读取媒体源：http(s) 链接先下载，否则当作本地文件路径读取。返回 (文件名, 字节)。
async fn load_media_source(http: &reqwest::Client, kind: &str, source: &str) -> Result<(String, Vec<u8>), String> {
    let label = reply_type_label(kind);
    // 与 daemon 的限制对齐：图片/语音 ≤ 25 MiB，视频 ≤ 512 MiB
    let limit: usize = if kind == "video" { 512 * 1024 * 1024 } else { 26_214_383 };

    if is_http_url(source) {
        let resp = http
            .get(source)
            .timeout(Duration::from_secs(180))
            .send()
            .await
            .map_err(|e| format!("下载{label}失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!("下载{label}失败：HTTP {}", resp.status().as_u16()));
        }
        if let Some(len) = resp.content_length() {
            if len as usize > limit {
                return Err(format!("{label}文件太大：{} 字节，超过上限 {} 字节", len, limit));
            }
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("下载{label}失败：{e}"))?
            .to_vec();
        if bytes.is_empty() {
            return Err(format!("{label}链接返回了空内容"));
        }
        if bytes.len() > limit {
            return Err(format!("{label}文件太大：{} 字节，超过上限 {} 字节", bytes.len(), limit));
        }
        Ok((file_name_from_url(source, kind), bytes))
    } else {
        let path = Path::new(source);
        let meta = std::fs::metadata(path).map_err(|e| format!("读不到{label}文件「{source}」：{e}"))?;
        if !meta.is_file() {
            return Err(format!("「{source}」不是文件"));
        }
        if meta.len() as usize > limit {
            return Err(format!("{label}文件太大：{} 字节，超过上限 {} 字节", meta.len(), limit));
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("media")
            .to_string();
        let bytes = std::fs::read(path).map_err(|e| format!("读取{label}文件失败：{e}"))?;
        if bytes.is_empty() {
            return Err(format!("{label}文件「{source}」是空的"));
        }
        Ok((name, bytes))
    }
}

fn default_ext(kind: &str) -> &'static str {
    match kind {
        "video" => "mp4",
        "voice" => "mp3",
        _ => "jpg",
    }
}

/// 从 URL 里取文件名（去掉协议、域名、查询串、锚点）；取不到就按类型给个默认名。
fn file_name_from_url(url: &str, kind: &str) -> String {
    let no_query = url.split(['?', '#']).next().unwrap_or(url);
    // 去掉 "scheme://host" 部分，只看路径；URL 以 / 结尾视为没有文件名
    let after_host = no_query.splitn(3, '/').nth(2).unwrap_or("");
    let seg = if after_host.ends_with('/') {
        ""
    } else {
        after_host.rsplit('/').next().unwrap_or("")
    };
    let mut name = seg.to_string();
    if name.is_empty() {
        name = format!("{}.{}", kind, default_ext(kind));
    } else if !name.contains('.') {
        name.push('.');
        name.push_str(default_ext(kind));
    }
    name
}

/// 按扩展名猜 MIME；猜不到就按回复类型给默认值。
fn guess_mime(kind: &str, file_name: &str) -> &'static str {
    let ext = file_name.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "3gp" => "video/3gpp",
        "3g2" => "video/3g2",
        "mj2" => "video/mj2",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "webm" => "audio/webm",
        "caf" => "audio/x-caf",
        "amr" => "audio/amr",
        _ => match kind {
            "image" => "image/jpeg",
            "video" => "video/mp4",
            "voice" => "audio/mpeg",
            _ => "application/octet-stream",
        },
    }
}

// ---------------------------------------------------------------------------
// 接口回复
// ---------------------------------------------------------------------------

/// 调用用户配置的 HTTP 接口并解析成回复内容。
/// 占位符 {keyword} {text} {sender} {group} 会在地址和请求体模板里被替换。
async fn call_api(http: &reqwest::Client, api: &ApiConfig, ctx: &RenderCtx<'_>) -> Result<Outgoing, String> {
    let url = render_template(api.url.trim(), ctx);
    if !is_http_url(&url) {
        return Err(format!("接口地址不合法：{url}"));
    }
    let method = api.method.trim().to_uppercase();
    let timeout = Duration::from_secs(api.timeout_secs.clamp(1, 30));

    let resp = if method == "POST" {
        let body_text = render_template(api.body.trim(), ctx);
        let mut req = http.post(&url).timeout(timeout);
        if !body_text.is_empty() {
            if serde_json::from_str::<Value>(&body_text).is_ok() {
                req = req.header("Content-Type", "application/json").body(body_text);
            } else {
                req = req
                    .header("Content-Type", "text/plain; charset=utf-8")
                    .body(body_text);
            }
        }
        req.send().await
    } else {
        http.get(&url).timeout(timeout).send().await
    }
    .map_err(|e| {
        if e.is_timeout() {
            format!("请求超时（{} 秒）", timeout.as_secs())
        } else {
            format!("请求失败：{e}")
        }
    })?;

    let status = resp.status();
    let text = resp.text().await.map_err(|e| format!("读取响应失败：{e}"))?;
    if !status.is_success() {
        let short: String = text.chars().take(120).collect();
        return Err(format!("接口返回 HTTP {}：{}", status.as_u16(), short));
    }

    // 没填结果字段：整段响应文本作为回复（如果它是带 type 的 JSON 对象，就按类型发送）
    if api.result_path.trim().is_empty() {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return Err("接口返回内容为空".to_string());
        }
        if let Ok(value) = serde_json::from_str::<Value>(&trimmed) {
            if let Some(out) = outgoing_from_value(&value) {
                return Ok(out);
            }
        }
        return Ok(Outgoing::Text(trimmed));
    }

    // 填了结果字段：按 JSON 解析后取对应路径
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("接口返回不是合法 JSON：{e}"))?;
    let picked = value_at_path(&value, &api.result_path)
        .ok_or_else(|| format!("接口返回里找不到字段「{}」", api.result_path.trim()))?;
    outgoing_from_value(picked).ok_or_else(|| format!("接口返回的字段「{}」是空值", api.result_path.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outgoing_from_text_value() {
        assert_eq!(
            outgoing_from_value(&json!("今天晴 26℃")),
            Some(Outgoing::Text("今天晴 26℃".to_string()))
        );
        assert_eq!(outgoing_from_value(&json!("")), None);
        assert_eq!(outgoing_from_value(&json!(12)), Some(Outgoing::Text("12".to_string())));
    }

    #[test]
    fn outgoing_from_typed_object() {
        let img = json!({"type":"image","url":"https://x.com/a.jpg"});
        assert_eq!(
            outgoing_from_value(&img),
            Some(Outgoing::Media {
                kind: "image".to_string(),
                sources: vec!["https://x.com/a.jpg".to_string()]
            })
        );
        let imgs = json!({"type":"image","urls":["https://x.com/a.jpg","https://x.com/b.png"]});
        assert_eq!(
            outgoing_from_value(&imgs),
            Some(Outgoing::Media {
                kind: "image".to_string(),
                sources: vec!["https://x.com/a.jpg".to_string(), "https://x.com/b.png".to_string()]
            })
        );
        let link = json!({"type":"link","url":"https://x.com","title":"标题","description":"描述"});
        assert_eq!(
            outgoing_from_value(&link),
            Some(Outgoing::Link {
                url: "https://x.com".to_string(),
                title: "标题".to_string(),
                description: "描述".to_string(),
                thumbnail_url: String::new()
            })
        );
        let card = json!({"type":"card","contactId":"self"});
        assert_eq!(
            outgoing_from_value(&card),
            Some(Outgoing::Card { contact_id: "self".to_string() })
        );
        let video = json!({"type":"video","url":"https://x.com/a.mp4"});
        assert_eq!(
            outgoing_from_value(&video),
            Some(Outgoing::Media { kind: "video".to_string(), sources: vec!["https://x.com/a.mp4".to_string()] })
        );
        // 没带 type 的对象：把 JSON 文本当回复
        let plain = json!({"data":{"text":"hi"}});
        assert_eq!(
            outgoing_from_value(&plain),
            Some(Outgoing::Text("{\"data\":{\"text\":\"hi\"}}".to_string()))
        );
    }

    #[test]
    fn mime_and_file_name() {
        assert_eq!(guess_mime("image", "a.JPG"), "image/jpeg");
        assert_eq!(guess_mime("voice", "note.mp3"), "audio/mpeg");
        assert_eq!(guess_mime("video", "clip.mov"), "video/quicktime");
        assert_eq!(guess_mime("image", "noext"), "image/jpeg");
        assert_eq!(
            file_name_from_url("https://x.com/pic/a.png?x=1#y", "image"),
            "a.png"
        );
        assert_eq!(file_name_from_url("https://x.com/pic/", "image"), "image.jpg");
        assert_eq!(file_name_from_url("https://x.com/", "image"), "image.jpg");
        assert_eq!(file_name_from_url("https://x.com/pic/name", "video"), "name.mp4");
    }

    #[test]
    fn plan_static_multi_images() {
        let rule = Rule {
            id: "r1".to_string(),
            enabled: true,
            action: "static".to_string(),
            match_mode: "contains".to_string(),
            keywords: vec!["图".to_string()],
            reply_type: "image".to_string(),
            reply: String::new(),
            media: crate::rules::MediaReply {
                source: "C:\\a.jpg\n\nhttps://x.com/{keyword}.png".to_string(),
            },
            link: Default::default(),
            card: Default::default(),
            api: Default::default(),
            builtin: false,
            title: String::new(),
        };
        let ctx = RenderCtx { keyword: "图", text: "图", sender: "s", group: "g" };
        assert_eq!(
            plan_static(&rule, &ctx),
            Some(Outgoing::Media {
                kind: "image".to_string(),
                sources: vec!["C:\\a.jpg".to_string(), "https://x.com/图.png".to_string()]
            })
        );
    }
}