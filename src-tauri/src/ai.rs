//! AI 大模型对话模块：兼容 OpenAI / DeepSeek / 通义千问等 `/chat/completions` 接口。
//! 支持按会话保留多轮上下文记忆、自定义系统提示词、触发前缀与 @ 触发。

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::settings::Settings;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ChatMsg {
    pub role: String,
    pub content: String,
}

pub type AiHistoryStore = HashMap<String, Vec<ChatMsg>>;

/// 把用户填写的 Base URL 规范化为 `/chat/completions` 完整地址。
pub fn completions_url(base_url: &str) -> Result<String, String> {
    let raw = base_url.trim().trim_end_matches('/');
    if raw.is_empty() {
        return Err("未填写 AI 接口 Base URL".to_string());
    }
    let lower = raw.to_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err("AI 接口地址必须以 http:// 或 https:// 开头".to_string());
    }
    if lower.ends_with("/chat/completions") {
        Ok(raw.to_string())
    } else if lower.ends_with("/v1") || lower.ends_with("/v1beta") {
        Ok(format!("{raw}/chat/completions"))
    } else {
        Ok(format!("{raw}/v1/chat/completions"))
    }
}

/// 拆分逗号分隔的触发前缀列表。
pub fn parse_prefixes(raw: &str) -> Vec<String> {
    raw.split([',', '，', '\n'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 判断消息是否命中 AI 触发条件，返回提取后的提问内容。
/// - `mentioned`: 原始消息是否以 @机器人 开头（已由上游判断）
pub fn match_trigger(settings: &Settings, thread: &str, text: &str, mentioned: bool) -> Option<String> {
    if !settings.ai_enabled {
        return None;
    }
    if !settings.ai_groups.is_empty() && !settings.ai_groups.iter().any(|g| g == thread) {
        return None;
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. 触发前缀匹配（不区分英文大小写）
    let lower = trimmed.to_lowercase();
    for prefix in parse_prefixes(&settings.ai_trigger_prefix) {
        let p_low = prefix.to_lowercase();
        let after = if let Some(r) = trimmed.strip_prefix(&prefix) {
            Some(r)
        } else if lower.starts_with(&p_low) && lower.len() == trimmed.len() {
            trimmed.get(p_low.len()..)
        } else {
            None
        };
        if let Some(raw_rest) = after {
            let rest = raw_rest
                .trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, ':' | '：' | ',' | '，')
                })
                .trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }

    // 2. @机器人 触发
    if settings.ai_reply_mention && mentioned {
        return Some(trimmed.to_string());
    }

    None
}

/// 判断消息是否为清空 AI 记忆的指令。
pub fn is_reset_command(text: &str) -> bool {
    matches!(
        text.trim(),
        "重置对话" | "清空记忆" | "忘记刚才" | "新对话" | "/reset"
    )
}

/// 调用大模型接口获取回复，并更新上下文历史（纯计算 + HTTP）。
pub async fn chat(
    http: &reqwest::Client,
    settings: &Settings,
    history: &mut Vec<ChatMsg>,
    sender_name: &str,
    prompt: &str,
) -> Result<String, String> {
    if settings.ai_api_key.trim().is_empty() {
        return Err("未填写 AI API Key".to_string());
    }
    let model = settings.ai_model.trim();
    if model.is_empty() {
        return Err("未填写 AI 模型名称".to_string());
    }
    let url = completions_url(&settings.ai_base_url)?;

    let mut messages: Vec<Value> = Vec::new();
    let sys = settings.ai_system_prompt.trim();
    if !sys.is_empty() {
        messages.push(json!({ "role": "system", "content": sys }));
    }

    let max_msgs = (settings.ai_history_turns.min(20) as usize) * 2;
    if max_msgs > 0 && !history.is_empty() {
        let start = history.len().saturating_sub(max_msgs);
        for m in &history[start..] {
            messages.push(json!({ "role": m.role, "content": m.content }));
        }
    }

    let user_content = if sender_name.trim().is_empty() {
        prompt.trim().to_string()
    } else {
        format!("{}: {}", sender_name.trim(), prompt.trim())
    };
    messages.push(json!({ "role": "user", "content": user_content }));

    let body = json!({
        "model": model,
        "messages": messages,
        "temperature": 0.7,
    });

    let resp = http
        .post(&url)
        .header("Authorization", format!("Bearer {}", settings.ai_api_key.trim()))
        .header("Content-Type", "application/json")
        .timeout(Duration::from_secs(45))
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "AI 接口请求超时（45 秒）".to_string()
            } else {
                format!("AI 接口请求失败：{e}")
            }
        })?;

    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| format!("读取 AI 响应失败：{e}"))?;
    if !status.is_success() {
        let msg = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| {
                v.pointer("/error/message")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| text.chars().take(160).collect());
        return Err(format!("AI 接口返回 HTTP {}：{}", status.as_u16(), msg));
    }

    let v: Value = serde_json::from_str(&text)
        .map_err(|e| format!("AI 返回不是合法 JSON：{e}"))?;
    let reply = v
        .pointer("/choices/0/message/content")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "AI 返回内容为空".to_string())?;

    if max_msgs > 0 {
        history.push(ChatMsg {
            role: "user".to_string(),
            content: user_content,
        });
        history.push(ChatMsg {
            role: "assistant".to_string(),
            content: reply.clone(),
        });
        if history.len() > max_msgs {
            let drain_n = history.len() - max_msgs;
            history.drain(..drain_n);
        }
    }

    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_completions_url() {
        assert_eq!(
            completions_url("https://api.openai.com/v1").unwrap(),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            completions_url("https://api.deepseek.com/").unwrap(),
            "https://api.deepseek.com/v1/chat/completions"
        );
        assert_eq!(
            completions_url("https://api.example.com/v1/chat/completions").unwrap(),
            "https://api.example.com/v1/chat/completions"
        );
        assert!(completions_url("").is_err());
        assert!(completions_url("ftp://x.com").is_err());
    }

    #[test]
    fn matches_prefix_and_mention() {
        let mut s = Settings::default();
        s.ai_enabled = true;
        s.ai_trigger_prefix = "ai, /ai, 问".to_string();
        s.ai_reply_mention = true;

        assert_eq!(
            match_trigger(&s, "g1@chatroom", "ai 今天适合穿什么", false),
            Some("今天适合穿什么".to_string())
        );
        assert_eq!(
            match_trigger(&s, "g1@chatroom", "AI：解释一下量子力学", false),
            Some("解释一下量子力学".to_string())
        );
        assert_eq!(
            match_trigger(&s, "g1@chatroom", "问 1+1等于几", false),
            Some("1+1等于几".to_string())
        );
        assert_eq!(
            match_trigger(&s, "g1@chatroom", "随便聊聊", false),
            None
        );
        assert_eq!(
            match_trigger(&s, "g1@chatroom", "在吗", true),
            Some("在吗".to_string())
        );

        s.ai_groups = vec!["g2@chatroom".to_string()];
        assert_eq!(
            match_trigger(&s, "g1@chatroom", "ai 你好", false),
            None
        );
        assert_eq!(
            match_trigger(&s, "g2@chatroom", "ai 你好", false),
            Some("你好".to_string())
        );
    }
}
