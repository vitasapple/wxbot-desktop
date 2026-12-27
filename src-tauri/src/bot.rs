//! 机器人主循环：消费 daemon 的 SSE 事件流（message.committed），
//! 拉取消息 → 匹配规则 → 生成回复（文本 / 图片（可多条）/ 链接 / 名片 / 合并转发）→ 调用 daemon 发送。

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::ai;
use crate::daemon::{enc, Daemon};
use crate::features;
use crate::materials::{now_secs, Material, MaterialStore};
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

/// 一条要发出去的回复：文本 / 链接卡片 / 名片 / 图片（可多条）/ 合并转发（聊天记录卡片）。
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
        /// 目前只发图片：image
        kind: String,
        /// 每条一个来源：本地文件路径或 http(s) 链接
        sources: Vec<String>,
    },
    /// 合并转发：把私聊引用保存的素材卡片（聊天记录 / 折叠消息）原样转发到群里
    Forward {
        /// 素材名称（对应私聊里 `存%名称` 的名称）
        alias: String,
    },
}

/// 固定回复规则 → 实际要发的内容（渲染占位符）。
pub(crate) fn plan_static(rule: &Rule, ctx: &RenderCtx<'_>) -> Option<Outgoing> {
    let rt = rule.reply_type.trim();
    let rt = if rt.is_empty() { "text" } else { rt };
    match rt {
        "image" => {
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
        "forward" => {
            let alias = render_template(rule.forward.alias.trim(), ctx).trim().to_string();
            if alias.is_empty() {
                None
            } else {
                Some(Outgoing::Forward { alias })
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
///   `{"type":"image","url":"..."}`、`{"type":"image","urls":["...","..."]}`（多张图）、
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
                // v0.4.0 起不再支持语音 / 视频回复
                "voice" | "video" => None,
                "image" => {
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
                "forward" | "chat_history" | "combine" => {
                    let mut alias = s("alias");
                    if alias.is_empty() {
                        alias = s("name");
                    }
                    if alias.is_empty() {
                        None
                    } else {
                        Some(Outgoing::Forward { alias })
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
pub(crate) fn brief_of(out: &Outgoing) -> String {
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
        Outgoing::Forward { alias } => format!("合并转发素材「{alias}」"),
    }
}

// ---------------------------------------------------------------------------
// 处理消息
// ---------------------------------------------------------------------------

static CHANCE_SEQ: AtomicU64 = AtomicU64::new(1);

fn rand_percent() -> u8 {
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = CHANCE_SEQ.fetch_add(1, Ordering::Relaxed);
    let mixed = ns ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((mixed % 100) + 1) as u8
}

/// 从微信入群系统消息（type=10000）中解析新成员昵称。
pub fn parse_group_join_names(body: &str) -> Option<String> {
    let b = body.trim();
    if b.is_empty() {
        return None;
    }
    if let Some(prefix) = b.strip_suffix("加入了群聊") {
        let head = prefix.trim();
        let target = if let Some(pos) = head.rfind("邀请") {
            head[pos + "邀请".len()..].trim()
        } else if let Some(pos) = head.find("通过") {
            head[..pos].trim()
        } else {
            head
        };
        let cleaned = target.replace(['"', '“', '”'], "").trim().to_string();
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    if let Some(prefix) = b.strip_suffix("joined the group chat") {
        let head = prefix.trim();
        let cleaned = head.replace(['"', '“', '”'], "").trim().to_string();
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    None
}

fn is_mentioned_to_bot(msg: &Value, body: &str, own_names: &[String]) -> bool {
    if msg.get("isMentioned").and_then(|v| v.as_bool()) == Some(true) {
        return true;
    }
    let trimmed = body.trim_start_matches(|c: char| c.is_whitespace());
    if let Some(rest) = trimmed.strip_prefix('@') {
        for own in own_names {
            let own = own.trim();
            if !own.is_empty() && rest.starts_with(own) {
                return true;
            }
        }
    }
    false
}

/// 处理一条新入库的消息：过滤 → 匹配规则 → 生成回复（固定 / 调接口 / AI）→ 发送。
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
    let msg_type = msg.get("type").and_then(|v| v.as_i64()).unwrap_or(0);
    let body = msg.get("body").and_then(|v| v.as_str()).unwrap_or("");
    let thread = msg.get("threadId").and_then(|v| v.as_str()).unwrap_or("");
    if thread.is_empty() {
        return;
    }
    let is_group = thread.ends_with("@chatroom");

    // 新人入群系统消息（type=10000）
    if msg_type == 10000 && is_group {
        let (settings, group_enabled) = {
            let state = app.state::<AppState>();
            let settings = state.settings.lock().unwrap().clone();
            let group_enabled = state.groups.lock().unwrap().is_enabled(thread);
            (settings, group_enabled)
        };
        if group_enabled
            && settings.welcome_enabled
            && (settings.welcome_groups.is_empty() || settings.welcome_groups.iter().any(|g| g == thread))
        {
            if let Some(newcomer) = parse_group_join_names(body) {
                let text = settings
                    .welcome_text
                    .replace("{newcomer}", &newcomer)
                    .replace("{group}", thread);
                if !text.trim().is_empty() {
                    let sends_path = format!("/v1/accounts/{}/sends", enc(account));
                    let idem = format!("wxbot-welcome-{mid}");
                    let payload = json!({ "threadId": thread, "text": text });
                    match daemon.post_json(&sends_path, &payload, Some(idem.as_str())).await {
                        Ok(_) => log(app, format!("新成员「{newcomer}」入群 → 已发送欢迎语")),
                        Err(e) => log(app, format!("发送入群欢迎语失败：{e}")),
                    }
                }
            }
        }
        return;
    }

    // 只处理别人发来的消息
    if msg.get("direction").and_then(|v| v.as_str()) != Some("incoming") {
        return;
    }
    // 只处理文本消息（type=1）和引用回复（type=49 且 appMessageType=57）
    let app_type = msg.get("appMessageType").and_then(|v| v.as_i64()).unwrap_or(0);
    if !(msg_type == 1 || (msg_type == 49 && app_type == 57)) {
        return;
    }
    let text = strip_leading_mentions(body);
    if text.is_empty() {
        return;
    }
    let sender = msg.get("senderId").and_then(|v| v.as_str()).unwrap_or("").to_string();

    // 素材管理指令（仅私聊）：引用一张聊天记录卡片 + 发送「存%名称」保存；发送「删%名称」删除。
    if !is_group {
        if let Some((op, alias)) = parse_material_command(&text) {
            handle_material_command(app, daemon, account, mid, &msg, thread, &sender, op, &alias).await;
            return;
        }
    }

    // 设置 / 群开关 / 规则 / 内置玩法 快照
    let (settings, rules, group_enabled, features_store, own_names) = {
        let state = app.state::<AppState>();
        let settings = state.settings.lock().unwrap().clone();
        let rules = state.rules.lock().unwrap().clone();
        let features_store = state.features.lock().unwrap().clone();
        let group_enabled = state.groups.lock().unwrap().is_enabled(thread);
        let own_names = state.bot.lock().unwrap().own_names.clone();
        (settings, rules, group_enabled, features_store, own_names)
    };

    if is_group {
        if !group_enabled {
            return;
        }
    } else if settings.group_only {
        return;
    }

    // 成员黑名单检查（匹配 wxid 或昵称）
    if !settings.blocked_senders.is_empty() {
        let need_name = settings
            .blocked_senders
            .iter()
            .any(|b| !b.starts_with("wxid_") && !b.starts_with("gh_"));
        let sname = if need_name {
            features::sender_name(app, daemon, account, &sender).await
        } else {
            String::new()
        };
        if settings.is_sender_blocked(&sender, &sname) {
            return;
        }
    }

    // 内置玩法优先于关键词规则
    let feature_hit = features::match_feature(&features_store, &text);

    // 关键词规则匹配（含适用群聊、规则独立冷却与随机触发率）
    let mut matched: Option<(Rule, String)> = None;
    if feature_hit.is_none() {
        let now_inst = Instant::now();
        for rule in &rules {
            if !rule.in_scope(thread) {
                continue;
            }
            if let Some(keyword) = rule.matches(&text) {
                if rule.cooldown_secs > 0 {
                    let state = app.state::<AppState>();
                    let key = format!("{}:{}", rule.id, thread);
                    let guard = state.rule_cooldowns.lock().unwrap();
                    if let Some(prev) = guard.get(&key) {
                        if now_inst.duration_since(*prev) < Duration::from_secs(rule.cooldown_secs) {
                            continue;
                        }
                    }
                }
                if rule.reply_chance < 100 && rand_percent() > rule.reply_chance {
                    continue;
                }
                matched = Some((rule.clone(), keyword));
                break;
            }
        }
    }

    let mentioned_bot = is_mentioned_to_bot(&msg, body, &own_names);
    let ai_reset = matched.is_none()
        && feature_hit.is_none()
        && settings.ai_enabled
        && (settings.ai_groups.is_empty() || settings.ai_groups.iter().any(|g| g == thread))
        && ai::is_reset_command(&text);
    let ai_prompt = if matched.is_none() && feature_hit.is_none() && !ai_reset {
        ai::match_trigger(&settings, thread, &text, mentioned_bot)
    } else {
        None
    };

    if matched.is_none() && feature_hit.is_none() && !ai_reset && ai_prompt.is_none() {
        return;
    }

    // 同一个会话的全局回复冷却，避免刷屏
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
        if last.len() > 500 {
            last.clear();
        }
    }

    // 命中内置玩法：执行并回复
    if let Some(hit) = feature_hit {
        let reply = features::execute(app, daemon, account, thread, &sender, hit).await;
        let outgoing = match &reply.action {
            features::FeatureAction::Text(t) => Outgoing::Text(t.clone()),
            features::FeatureAction::Image(url) => Outgoing::Media {
                kind: "image".to_string(),
                sources: vec![url.clone()],
            },
        };
        let materials = {
            let state = app.state::<AppState>();
            let store = state.materials.lock().unwrap();
            store.clone()
        };
        let result = send_outgoing(daemon, account, thread, mid, &outgoing, &materials).await;
        let state = app.state::<AppState>();
        match result {
            Ok(()) => {
                {
                    let mut bot = state.bot.lock().unwrap();
                    bot.handled += 1;
                }
                log(
                    app,
                    format!("命中内置玩法「{}」→ 已回复：{}", reply.title, brief_of(&outgoing)),
                );
            }
            Err(e) => {
                {
                    let mut bot = state.bot.lock().unwrap();
                    bot.last_error = e.clone();
                }
                log(app, format!("命中内置玩法「{}」但回复失败：{e}", reply.title));
            }
        }
        let _ = &reply.id;
        return;
    }

    // AI 清空记忆指令
    if ai_reset {
        {
            let state = app.state::<AppState>();
            state.ai_history.lock().unwrap().remove(thread);
        }
        let outgoing = Outgoing::Text("🧹 已清空本会话的 AI 对话记忆。".to_string());
        let materials = app.state::<AppState>().materials.lock().unwrap().clone();
        if let Err(e) = send_outgoing(daemon, account, thread, mid, &outgoing, &materials).await {
            log(app, format!("回复清空记忆失败：{e}"));
        } else {
            app.state::<AppState>().bot.lock().unwrap().handled += 1;
            log(app, "已清空会话 AI 对话记忆");
        }
        return;
    }

    // AI 对话回复
    if let Some(prompt) = ai_prompt {
        let sname = features::sender_name(app, daemon, account, &sender).await;
        let mut hist = {
            let state = app.state::<AppState>();
            let map = state.ai_history.lock().unwrap();
            map.get(thread).cloned().unwrap_or_default()
        };
        let ai_res = ai::chat(&daemon.http, &settings, &mut hist, &sname, &prompt).await;
        match ai_res {
            Ok(reply_text) => {
                {
                    let state = app.state::<AppState>();
                    let mut map = state.ai_history.lock().unwrap();
                    if map.len() > 200 {
                        map.clear();
                    }
                    map.insert(thread.to_string(), hist);
                }
                let outgoing = Outgoing::Text(reply_text);
                let materials = app.state::<AppState>().materials.lock().unwrap().clone();
                let res = send_outgoing(daemon, account, thread, mid, &outgoing, &materials).await;
                let state = app.state::<AppState>();
                match res {
                    Ok(()) => {
                        state.bot.lock().unwrap().handled += 1;
                        log(app, format!("AI 对话已回复：{}", brief_of(&outgoing)));
                    }
                    Err(e) => {
                        state.bot.lock().unwrap().last_error = e.clone();
                        log(app, format!("AI 对话发送失败：{e}"));
                    }
                }
            }
            Err(e) => {
                log(app, format!("AI 接口调用失败：{e}"));
            }
        }
        return;
    }

    let Some((rule, keyword)) = matched else {
        return;
    };

    if rule.cooldown_secs > 0 {
        let state = app.state::<AppState>();
        let mut guard = state.rule_cooldowns.lock().unwrap();
        if guard.len() > 1000 {
            guard.clear();
        }
        guard.insert(format!("{}:{}", rule.id, thread), Instant::now());
    }

    let uses_name = [
        rule.reply.as_str(),
        rule.media.source.as_str(),
        rule.link.url.as_str(),
        rule.link.title.as_str(),
        rule.link.description.as_str(),
        rule.link.thumbnail_url.as_str(),
        rule.card.contact_id.as_str(),
        rule.forward.alias.as_str(),
        rule.api.url.as_str(),
        rule.api.body.as_str(),
    ]
    .iter()
    .any(|s| s.contains("{sender_name}"));
    let resolved_name = if uses_name {
        features::sender_name(app, daemon, account, &sender).await
    } else {
        String::new()
    };

    let ctx = RenderCtx {
        keyword: &keyword,
        text: &text,
        sender: &sender,
        sender_name: &resolved_name,
        group: thread,
    };

    // 生成回复：固定内容（文本/图片/链接/名片）或 调接口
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

    if let Outgoing::Forward { alias } = &reply {
        log(
            app,
            format!("命中关键词「{keyword}」→ 正在转发素材「{alias}」…"),
        );
    }

    if let Outgoing::Media { sources, .. } = &reply {
        if sources.len() > 1 {
            log(
                app,
                format!(
                    "命中关键词「{keyword}」→ 正在发送图片（共 {} 条），请稍候…",
                    sources.len()
                ),
            );
        } else {
            log(app, format!("命中关键词「{keyword}」→ 正在发送图片…"));
        }
    }

    let materials = {
        let state = app.state::<AppState>();
        let store = state.materials.lock().unwrap();
        store.clone()
    };
    let result = send_outgoing(&daemon, account, thread, mid, &reply, &materials).await;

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
    materials: &MaterialStore,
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
        Outgoing::Forward { alias } => {
            let Some(material) = materials.find(alias) else {
                return Err(format!(
                    "没有找到素材「{alias}」：请私聊机器人，引用一张聊天记录卡片并发送 存%{alias} 保存素材"
                ));
            };
            // 单独转发（separate）：把收到的聊天记录卡片原样转到目标群，不再包一层
            let body = json!({
                "destination": thread,
                "messageIds": [material.message_id],
                "mode": "separate",
            });
            let resp = daemon
                .post_json(
                    &format!("/v1/accounts/{}/forwards", enc(account)),
                    &body,
                    Some(idem.as_str()),
                )
                .await?;
            if let Some(op_id) = resp.get("id").and_then(|v| v.as_str()) {
                if !op_id.is_empty() {
                    wait_account_operation(daemon, account, op_id).await?;
                }
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// 聊天记录素材：私聊引用卡片 + 「存%名称」保存 / 「删%名称」删除
// ---------------------------------------------------------------------------

/// 解析素材管理指令：`存%名称` / `删%名称`（分隔符必须是 %，名称不能带空格）。
fn parse_material_command(text: &str) -> Option<(char, String)> {
    let t = text.trim();
    for op in ['存', '删'] {
        let prefix = format!("{op}%");
        if let Some(rest) = t.strip_prefix(&prefix) {
            let alias = rest.trim();
            // 名称不能为空、不超过 32 个字、不能带空格
            if !alias.is_empty()
                && alias.chars().count() <= 32
                && !alias.chars().any(|c| c.is_whitespace())
            {
                return Some((op, alias.to_string()));
            }
        }
    }
    None
}

/// 处理素材管理指令（仅私聊、仅管理员），并给管理员发一条回执。
async fn handle_material_command(
    app: &AppHandle,
    daemon: &Daemon,
    account: &str,
    mid: &str,
    msg: &Value,
    thread: &str,
    sender: &str,
    op: char,
    alias: &str,
) {
    // 管理员校验：第一个保存素材的人自动成为管理员；之后只认他
    let admin = {
        let state = app.state::<AppState>();
        let store = state.materials.lock().unwrap();
        store.admin.clone()
    };
    if !admin.is_empty() && admin != sender {
        log(
            app,
            format!("忽略非管理员发来的素材指令：{op}%{alias}（发送者 {sender}）"),
        );
        return;
    }

    let reply_text = match op {
        '存' => save_material_from_quote(app, daemon, account, msg, thread, sender, alias).await,
        _ => delete_material_command(app, alias),
    };

    let res = daemon
        .post_json(
            &format!("/v1/accounts/{}/sends", enc(account)),
            &json!({ "threadId": thread, "text": reply_text }),
            Some(format!("wxbot-mat-{mid}").as_str()),
        )
        .await;
    if let Err(e) = res {
        log(app, format!("素材指令回执发送失败：{e}"));
    }
}

/// 保存素材：取「存%名称」这条引用回复所引用的聊天记录卡片，记下它的消息 ID。
async fn save_material_from_quote(
    app: &AppHandle,
    daemon: &Daemon,
    account: &str,
    msg: &Value,
    thread: &str,
    sender: &str,
    alias: &str,
) -> String {
    let has_quote = msg.get("quote").map(|q| !q.is_null()).unwrap_or(false);
    if !has_quote {
        return format!("请「引用」一张聊天记录卡片（合并转发消息），再发送 存%{alias}");
    }
    let quoted_server = msg
        .pointer("/quote/serverId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // 看这个私聊里最近的消息，找出被引用的那张聊天记录卡片（49/19，或 49/40 存根）
    let items = match daemon
        .get_json(&format!(
            "/v1/accounts/{}/threads/{}/messages?limit=50",
            enc(account),
            enc(thread)
        ))
        .await
    {
        Ok(page) => page
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default(),
        Err(e) => return format!("读取聊天记录失败：{e}"),
    };
    let is_history_card = |m: &Value| {
        m.get("type").and_then(|v| v.as_i64()) == Some(49)
            && matches!(
                m.get("appMessageType").and_then(|v| v.as_i64()),
                Some(19) | Some(40)
            )
    };
    let card = items
        .iter()
        .find(|m| {
            is_history_card(m)
                && (quoted_server.is_empty()
                    || m.get("serverId").and_then(|v| v.as_str()) == Some(quoted_server.as_str()))
        })
        .or_else(|| items.iter().find(|m| is_history_card(m)));
    let Some(card) = card else {
        return format!(
            "没找到你引用的聊天记录卡片：请引用一条「聊天记录」卡片（合并转发的多条消息），再发送 存%{alias}"
        );
    };
    let Some(card_id) = card.get("id").and_then(|v| v.as_str()).map(|x| x.to_string()) else {
        return "这张卡片还没同步完成，请过几秒再引用它发一次 存%{alias}".to_string();
    };

    // 列表项里可能不带 chatHistory，再取一次单条详情拿标题和预览
    let mut detail = card.clone();
    if detail.get("chatHistory").map(|v| v.is_null()).unwrap_or(true) {
        if let Ok(full) = daemon
            .get_json(&format!(
                "/v1/accounts/{}/messages/{}",
                enc(account),
                enc(&card_id)
            ))
            .await
        {
            detail = full;
        }
    }
    let info = describe_history(&detail);

    let material = Material {
        alias: alias.to_string(),
        message_id: card_id,
        title: info.title.clone(),
        count: info.count,
        preview: info.preview.clone(),
        saved_at: now_secs(),
    };

    let (replaced, saved) = {
        let state = app.state::<AppState>();
        let mut store = state.materials.lock().unwrap();
        let mut next = store.clone();
        if next.admin.is_empty() {
            next.admin = sender.to_string();
        }
        let replaced = next.find(alias).is_some();
        next.upsert(material);
        match crate::materials::write_materials(&state.materials_path, &next) {
            Ok(()) => {
                *store = next;
                (replaced, true)
            }
            Err(e) => {
                let _ = e;
                (replaced, false)
            }
        }
    };
    if !saved {
        return format!("保存素材「{alias}」失败，请稍后再试");
    }
    log(
        app,
        format!(
            "{}素材「{alias}」：{}（{} 条）",
            if replaced { "更新" } else { "保存" },
            info.title,
            info.count
        ),
    );
    let action = if replaced { "已更新" } else { "已保存" };
    format!(
        "✅ {action}素材「{alias}」：{}，共 {} 条。在软件「固定回复」里加一条合并转发规则、素材名称填「{alias}」，群里命中关键词就会原样转发。",
        info.title, info.count
    )
}

/// 删除素材（私聊 `删%名称`）。
fn delete_material_command(app: &AppHandle, alias: &str) -> String {
    let state = app.state::<AppState>();
    let mut store = state.materials.lock().unwrap();
    let mut next = store.clone();
    if !next.remove(alias) {
        return format!("没有找到素材「{alias}」");
    }
    if let Err(e) = crate::materials::write_materials(&state.materials_path, &next) {
        return format!("删除素材「{alias}」失败：{e}");
    }
    *store = next;
    log(app, format!("删除素材「{alias}」"));
    format!("🗑️ 已删除素材「{alias}」")
}

#[derive(Debug, PartialEq)]
struct HistoryInfo {
    title: String,
    count: u32,
    preview: String,
}

/// 从聊天记录卡片消息里提取标题、条数和前几条的文字预览。
fn describe_history(msg: &Value) -> HistoryInfo {
    let history = msg.get("chatHistory").filter(|v| !v.is_null());
    let title = history
        .and_then(|h| h.get("title"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let body = msg.get("body").and_then(|v| v.as_str()).unwrap_or("").trim();
            let first: String = body
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .chars()
                .take(30)
                .collect();
            if first.is_empty() {
                "聊天记录".to_string()
            } else {
                first
            }
        });
    let items = history
        .and_then(|h| h.get("items"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let count = items.len() as u32;
    let mut parts: Vec<String> = Vec::new();
    for item in items.iter().take(6) {
        let text = item
            .get("text")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                item.get("title")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| item.get("kind").and_then(|v| v.as_str()));
        if let Some(t) = text {
            let line: String = t
                .trim()
                .replace(['\n', '\r'], " ")
                .chars()
                .take(24)
                .collect();
            if !line.is_empty() && !parts.contains(&line) {
                parts.push(line);
            }
        }
    }
    let mut preview = parts.join(" / ");
    if count as usize > 6 {
        preview.push_str(" …");
    }
    HistoryInfo {
        title,
        count,
        preview: preview.chars().take(120).collect(),
    }
}

/// 轮询转发操作直到成功或失败。
async fn wait_account_operation(daemon: &Daemon, account: &str, op_id: &str) -> Result<(), String> {
    let path = format!(
        "/v1/accounts/{}/account-operations/{}",
        enc(account),
        enc(op_id)
    );
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(1000)).await;
        let op = daemon.get_json(&path).await?;
        let state = op.get("state").and_then(|v| v.as_str()).unwrap_or("");
        match state {
            "succeeded" => return Ok(()),
            "failed" | "cancelled" | "needs_review" => {
                let detail = describe_operation_failure(op.get("result"));
                return Err(format!("合并转发失败（{state}{detail}）"));
            }
            _ => continue,
        }
    }
    Err("合并转发超时：后台还在处理这条消息".to_string())
}

fn describe_operation_failure(result: Option<&Value>) -> String {
    let Some(r) = result else {
        return String::new();
    };
    let text = if let Some(s) = r.as_str() {
        s.to_string()
    } else if let Some(s) = r
        .get("error")
        .or_else(|| r.get("message"))
        .or_else(|| r.get("reason"))
        .and_then(|v| v.as_str())
    {
        s.to_string()
    } else if r.is_null() || r.as_object().map(|o| o.is_empty()).unwrap_or(false) {
        String::new()
    } else {
        r.to_string()
    };
    if text.is_empty() {
        String::new()
    } else {
        format!("：{}", text.chars().take(120).collect::<String>())
    }
}

/// 发送一张图片：读取本地文件或下载链接 → 上传 → 提交发送 → 轮询发送任务。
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
    // 与 daemon 的限制对齐：图片 ≤ 25 MiB
    let limit: usize = 26_214_383;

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

fn default_ext(_kind: &str) -> &'static str {
    "jpg"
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
        _ => match kind {
            "image" => "image/jpeg",
            _ => "application/octet-stream",
        },
    }
}

// ---------------------------------------------------------------------------
// 接口回复
// ---------------------------------------------------------------------------

/// 调用用户配置的 HTTP 接口并解析成回复内容。
/// 占位符 {keyword} {text} {sender} {group} 会在地址和请求体模板里被替换。
pub(crate) async fn call_api(http: &reqwest::Client, api: &ApiConfig, ctx: &RenderCtx<'_>) -> Result<Outgoing, String> {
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
    outgoing_from_value(picked).ok_or_else(|| {
        format!(
            "接口返回的字段「{}」是空值，或是不支持的回复类型（仅支持 text / image / link / card）",
            api.result_path.trim()
        )
    })
}

// ---------------------------------------------------------------------------
// 定时发送：到点后按规则 / 素材生成内容并发到目标群
// ---------------------------------------------------------------------------

/// 执行一条到点的定时任务。Ok 返回结果摘要；Err 返回失败原因。
pub async fn fire_schedule(
    app: &AppHandle,
    daemon: &Daemon,
    account: &str,
    sched: &crate::schedules::Schedule,
) -> Result<String, String> {
    let now = now_secs();
    if now > sched.run_at.saturating_add(300) {
        return Err("已错过定时时间（当时机器人没有运行），本次未发送".to_string());
    }
    let state = app.state::<AppState>();
    let (rule, enabled_groups, materials) = {
        let rule = if sched.kind == "rule" {
            let rules = state.rules.lock().unwrap();
            match rules.iter().find(|r| r.id == sched.rule_id) {
                Some(r) => Some(r.clone()),
                None => return Err("这条定时任务对应的回复规则已被删除".to_string()),
            }
        } else {
            None
        };
        let enabled_groups: Vec<String> = {
            let store = state.groups.lock().unwrap();
            store
                .items
                .iter()
                .filter(|g| g.enabled)
                .map(|g| g.id.clone())
                .collect()
        };
        let materials = state.materials.lock().unwrap().clone();
        (rule, enabled_groups, materials)
    };

    // 目标群：没指定就所有已启用的群；指定了就取其中已启用的群
    let mut threads: Vec<String> = if sched.groups.is_empty() {
        match &rule {
            Some(r) if !r.groups.is_empty() => r
                .groups
                .iter()
                .filter(|g| enabled_groups.contains(g))
                .cloned()
                .collect(),
            _ => enabled_groups.clone(),
        }
    } else {
        sched
            .groups
            .iter()
            .filter(|g| enabled_groups.contains(g))
            .cloned()
            .collect()
    };
    if let Some(r) = &rule {
        threads.retain(|t| r.in_scope(t));
    }
    let mut seen = std::collections::HashSet::new();
    threads.retain(|t| seen.insert(t.clone()));
    if threads.is_empty() {
        return Err("没有可发送的群：目标群都没启用机器人，或不在规则的「适用群聊」里".to_string());
    }
    if sched.kind == "forward" && materials.find(&sched.alias).is_none() {
        return Err(format!("没有找到素材「{}」，可能已经被删除", sched.alias));
    }

    let mut ok = 0usize;
    let mut errors: Vec<String> = Vec::new();
    for thread in &threads {
        let out = if sched.kind == "text" {
            let txt = sched.text.trim();
            if txt.is_empty() {
                let gname = state.groups.lock().unwrap().name_of(thread);
                errors.push(format!("群「{gname}」：定时文案为空"));
                continue;
            }
            Outgoing::Text(txt.to_string())
        } else {
            match &rule {
                None => Outgoing::Forward {
                    alias: sched.alias.clone(),
                },
                Some(r) => {
                    let kw = r.keywords.first().cloned().unwrap_or_default();
                    let ctx = RenderCtx {
                        keyword: &kw,
                        text: &kw,
                        sender: "wxbot",
                        sender_name: "wxbot",
                        group: thread,
                    };
                    if r.action == "api" {
                        match call_api(&daemon.http, &r.api, &ctx).await {
                            Ok(o) => o,
                            Err(e) => {
                                let fb = r.api.fallback.trim().to_string();
                                if fb.is_empty() {
                                    let gname = state.groups.lock().unwrap().name_of(thread);
                                    errors.push(format!("群「{gname}」接口调用失败：{e}"));
                                    continue;
                                }
                                Outgoing::Text(fb)
                            }
                        }
                    } else {
                        match plan_static(r, &ctx) {
                            Some(o) => o,
                            None => {
                                let gname = state.groups.lock().unwrap().name_of(thread);
                                errors.push(format!("群「{gname}」：这条规则的回复内容为空"));
                                continue;
                            }
                        }
                    }
                }
            }
        };
        let mid = format!("sched-{}-{}-{}", sched.id, sched.run_at, thread);
        match send_outgoing(daemon, account, thread, &mid, &out, &materials).await {
            Ok(()) => ok += 1,
            Err(e) => {
                let gname = state.groups.lock().unwrap().name_of(thread);
                errors.push(format!("群「{gname}」：{e}"));
            }
        }
    }
    let total = threads.len();
    if ok == 0 {
        return Err(if errors.is_empty() {
            "没有群发送成功".to_string()
        } else {
            errors.join("；")
        });
    }
    {
        let mut bot = state.bot.lock().unwrap();
        bot.handled += ok as u64;
    }
    if errors.is_empty() {
        Ok(format!("已发送到 {ok} 个群"))
    } else {
        Ok(format!("部分成功（{ok}/{total}）：{}", errors.join("；")))
    }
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
        // v0.4.0 起不再支持语音/视频
        let video = json!({"type":"video","url":"https://x.com/a.mp4"});
        assert_eq!(outgoing_from_value(&video), None);
        let voice = json!({"type":"voice","url":"https://x.com/a.mp3"});
        assert_eq!(outgoing_from_value(&voice), None);
        let fwd = json!({"type":"forward","alias":"资料"});
        assert_eq!(
            outgoing_from_value(&fwd),
            Some(Outgoing::Forward { alias: "资料".to_string() })
        );
        let fwd2 = json!({"type":"chat_history","name":"教程"});
        assert_eq!(
            outgoing_from_value(&fwd2),
            Some(Outgoing::Forward { alias: "教程".to_string() })
        );
        assert_eq!(outgoing_from_value(&json!({"type":"forward"})), None);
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
        assert_eq!(guess_mime("image", "b.PNG"), "image/png");
        assert_eq!(guess_mime("image", "noext"), "image/jpeg");
        assert_eq!(
            file_name_from_url("https://x.com/pic/a.png?x=1#y", "image"),
            "a.png"
        );
        assert_eq!(file_name_from_url("https://x.com/pic/", "image"), "image.jpg");
        assert_eq!(file_name_from_url("https://x.com/", "image"), "image.jpg");
        assert_eq!(file_name_from_url("https://x.com/pic/name", "image"), "name.jpg");
    }

    #[test]
    fn parse_material_command_works() {
        assert_eq!(
            parse_material_command("存%资料"),
            Some(('存', "资料".to_string()))
        );
        assert_eq!(
            parse_material_command(" 存% 教程合集 "),
            Some(('存', "教程合集".to_string()))
        );
        assert_eq!(
            parse_material_command("删%资料"),
            Some(('删', "资料".to_string()))
        );
        // 不认空格分隔
        assert_eq!(parse_material_command("存 资料"), None);
        assert_eq!(parse_material_command("存%"), None);
        // 名称里不能带空格（分隔符只认 %）
        assert_eq!(parse_material_command("存%资料 合集"), None);
        assert_eq!(parse_material_command("你好"), None);
    }

    #[test]
    fn describe_history_extracts_title_count_preview() {
        let card = json!({
            "id": "card-1",
            "type": 49,
            "appMessageType": 19,
            "body": "群聊的聊天记录",
            "chatHistory": {
                "title": "资料群聊的聊天记录",
                "items": [
                    {"kind":"text","text":"第一条资料"},
                    {"kind":"image"},
                    {"kind":"text","text":"第二条资料\n换行"},
                    {"kind":"link","title":"链接标题"}
                ]
            }
        });
        let info = describe_history(&card);
        assert_eq!(info.title, "资料群聊的聊天记录");
        assert_eq!(info.count, 4);
        assert_eq!(info.preview, "第一条资料 / image / 第二条资料 换行 / 链接标题");

        // 没有 chatHistory 时退回 body 当标题
        let stub = json!({"type": 49, "appMessageType": 19, "body": "某某和某某的聊天记录"});
        let info = describe_history(&stub);
        assert_eq!(info.title, "某某和某某的聊天记录");
        assert_eq!(info.count, 0);
        assert_eq!(info.preview, "");
    }

    #[test]
    fn plan_static_forward() {
        let rule = Rule {
            id: "r2".to_string(),
            enabled: true,
            action: "static".to_string(),
            match_mode: "contains".to_string(),
            keywords: vec!["资料".to_string()],
            groups: Vec::new(),
            reply_type: "forward".to_string(),
            reply: String::new(),
            media: Default::default(),
            link: Default::default(),
            card: Default::default(),
            forward: crate::rules::ForwardReply {
                alias: "资料".to_string(),
            },
            api: Default::default(),
            builtin: false,
            title: String::new(),
            cooldown_secs: 0,
            reply_chance: 100,
        };
        let ctx = RenderCtx { keyword: "资料", text: "资料", sender: "s", sender_name: "张三", group: "g" };
        assert_eq!(
            plan_static(&rule, &ctx),
            Some(Outgoing::Forward { alias: "资料".to_string() })
        );
    }

    #[test]
    fn plan_static_multi_images() {
        let rule = Rule {
            id: "r1".to_string(),
            enabled: true,
            action: "static".to_string(),
            match_mode: "contains".to_string(),
            keywords: vec!["图".to_string()],
            groups: Vec::new(),
            reply_type: "image".to_string(),
            reply: String::new(),
            media: crate::rules::MediaReply {
                source: "C:\\a.jpg\n\nhttps://x.com/{keyword}.png".to_string(),
            },
            link: Default::default(),
            card: Default::default(),
            forward: Default::default(),
            api: Default::default(),
            builtin: false,
            title: String::new(),
            cooldown_secs: 0,
            reply_chance: 100,
        };
        let ctx = RenderCtx { keyword: "图", text: "图", sender: "s", sender_name: "张三", group: "g" };
        assert_eq!(
            plan_static(&rule, &ctx),
            Some(Outgoing::Media {
                kind: "image".to_string(),
                sources: vec!["C:\\a.jpg".to_string(), "https://x.com/图.png".to_string()]
            })
        );
    }

    #[test]
    fn parses_group_join_messages() {
        assert_eq!(
            parse_group_join_names("你邀请\"小明\"加入了群聊"),
            Some("小明".to_string())
        );
        assert_eq!(
            parse_group_join_names("\"老王\"邀请\"小红\"、\"小刚\"加入了群聊"),
            Some("小红、小刚".to_string())
        );
        assert_eq!(
            parse_group_join_names("\"张三\"通过扫描二维码加入了群聊"),
            Some("张三".to_string())
        );
        assert_eq!(
            parse_group_join_names("\"李四\"通过扫描\"老王\"分享的二维码加入了群聊"),
            Some("李四".to_string())
        );
        assert_eq!(
            parse_group_join_names("\"Alice\" joined the group chat"),
            Some("Alice".to_string())
        );
        assert_eq!(parse_group_join_names("你撤回了一条消息"), None);
    }
}