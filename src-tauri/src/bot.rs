//! 机器人主循环：消费 daemon 的 SSE 事件流（message.committed），
//! 拉取消息 → 匹配规则 → 调用 daemon 发送接口回复。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::daemon::{enc, Daemon};
use crate::rules::{extract_result, render_template, strip_leading_mentions, ApiConfig, RenderCtx};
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

/// 处理一条新入库的消息：过滤 → 匹配规则 → 生成回复（固定文本 / 调接口）→ 发送。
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
        let mut hit: Option<(crate::rules::Rule, String)> = None;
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

    // 生成回复：固定文本 或 调接口
    let is_api = rule.action == "api";
    let reply: Option<String> = if is_api {
        match call_api(&daemon.http, &rule.api, &ctx).await {
            Ok(value) => Some(value),
            Err(e) => {
                log(app, format!("接口调用失败（关键词「{keyword}」）：{e}"));
                let fallback = rule.api.fallback.trim().to_string();
                if fallback.is_empty() {
                    None
                } else {
                    Some(fallback)
                }
            }
        }
    } else {
        let rendered = render_template(rule.reply.trim(), &ctx).trim().to_string();
        if rendered.is_empty() {
            None
        } else {
            Some(rendered)
        }
    };
    let Some(reply) = reply else {
        return;
    };

    let send_body = json!({ "threadId": thread, "text": reply.clone() });
    // 幂等键用消息 ID：同一条消息即使重复处理也不会发出两条
    let idem = format!("wxbot-{}", mid);
    let result = daemon
        .post_json(
            &format!("/v1/accounts/{}/sends", enc(account)),
            &send_body,
            Some(idem.as_str()),
        )
        .await;

    let state = app.state::<AppState>();
    match result {
        Ok(_) => {
            {
                let mut bot = state.bot.lock().unwrap();
                bot.handled += 1;
            }
            let shown: String = reply.chars().take(60).collect();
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

/// 调用用户配置的 HTTP 接口并取出回复文本。
/// 占位符 {keyword} {text} {sender} {group} 会在地址和请求体模板里被替换。
async fn call_api(http: &reqwest::Client, api: &ApiConfig, ctx: &RenderCtx<'_>) -> Result<String, String> {
    let url = render_template(api.url.trim(), ctx);
    if !(url.starts_with("http://") || url.starts_with("https://")) {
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

    // 没填结果字段：整段响应文本作为回复
    if api.result_path.trim().is_empty() {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return Err("接口返回内容为空".to_string());
        }
        return Ok(trimmed);
    }

    // 填了结果字段：按 JSON 解析后取对应路径
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("接口返回不是合法 JSON：{e}"))?;
    extract_result(&value, &api.result_path).ok_or_else(|| format!("接口返回里找不到字段「{}」", api.result_path.trim()))
}