//! 机器人设置：冷却、群聊/私聊开关、天气数据源、AI 对话配置、入群欢迎语、黑名单。
//! 存 app data 目录下的 settings.json。

use std::path::Path;

use serde::{Deserialize, Serialize};

fn default_cooldown() -> u64 {
    1200
}

fn default_true() -> bool {
    true
}

fn default_weather_source() -> String {
    "auto".to_string()
}

fn default_ai_prompt() -> String {
    "你是一个友善、简洁、幽默的微信群助手，请用自然的中文回答群友的问题。".to_string()
}

fn default_ai_prefix() -> String {
    "ai, /ai, 问".to_string()
}

fn default_ai_turns() -> u32 {
    6
}

fn default_welcome_text() -> String {
    "欢迎 {newcomer} 加入本群！发送「帮助」查看机器人功能 🎉".to_string()
}

/// 构建时可通过环境变量预置和风天气的 API Host / API Key（仓库里不写死密钥）。
fn default_qweather_host() -> String {
    option_env!("QWEATHER_API_HOST")
        .unwrap_or("")
        .trim()
        .to_string()
}

fn default_qweather_key() -> String {
    option_env!("QWEATHER_API_KEY")
        .unwrap_or("")
        .trim()
        .to_string()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// 同一个群两次自动回复之间的最短间隔（毫秒）
    #[serde(default = "default_cooldown")]
    pub cooldown_ms: u64,
    /// 只回复群聊（关闭后私聊命中关键词也会回复）
    #[serde(default = "default_true")]
    pub group_only: bool,
    /// 天气数据源：auto / qweather / open-meteo
    #[serde(default = "default_weather_source")]
    pub weather_source: String,
    /// 和风天气 API Host
    #[serde(default = "default_qweather_host")]
    pub qweather_host: String,
    /// 和风天气 API KEY
    #[serde(default = "default_qweather_key")]
    pub qweather_key: String,

    // --- AI 对话 ---
    #[serde(default)]
    pub ai_enabled: bool,
    #[serde(default)]
    pub ai_base_url: String,
    #[serde(default)]
    pub ai_api_key: String,
    #[serde(default)]
    pub ai_model: String,
    #[serde(default = "default_ai_prompt")]
    pub ai_system_prompt: String,
    #[serde(default = "default_ai_prefix")]
    pub ai_trigger_prefix: String,
    #[serde(default = "default_true")]
    pub ai_reply_mention: bool,
    #[serde(default = "default_ai_turns")]
    pub ai_history_turns: u32,
    #[serde(default)]
    pub ai_groups: Vec<String>,

    // --- 新人入群欢迎语 ---
    #[serde(default)]
    pub welcome_enabled: bool,
    #[serde(default = "default_welcome_text")]
    pub welcome_text: String,
    #[serde(default)]
    pub welcome_groups: Vec<String>,

    // --- 成员黑名单（忽略这些发送者的消息，防刷屏/防机器人互怼） ---
    #[serde(default)]
    pub blocked_senders: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cooldown_ms: default_cooldown(),
            group_only: true,
            weather_source: default_weather_source(),
            qweather_host: default_qweather_host(),
            qweather_key: default_qweather_key(),
            ai_enabled: false,
            ai_base_url: String::new(),
            ai_api_key: String::new(),
            ai_model: String::new(),
            ai_system_prompt: default_ai_prompt(),
            ai_trigger_prefix: default_ai_prefix(),
            ai_reply_mention: true,
            ai_history_turns: default_ai_turns(),
            ai_groups: Vec::new(),
            welcome_enabled: false,
            welcome_text: default_welcome_text(),
            welcome_groups: Vec::new(),
            blocked_senders: Vec::new(),
        }
    }
}

fn clean_group_list(groups: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    groups
        .into_iter()
        .map(|g| g.trim().to_string())
        .filter(|g| !g.is_empty() && g.ends_with("@chatroom"))
        .filter(|g| seen.insert(g.clone()))
        .collect()
}

impl Settings {
    pub fn normalized(mut self) -> Settings {
        self.cooldown_ms = self.cooldown_ms.min(60_000);
        let mut host = self.qweather_host.trim().trim_end_matches('/').to_string();
        for p in ["https://", "http://"] {
            if let Some(rest) = host.strip_prefix(p) {
                host = rest.trim_end_matches('/').to_string();
                break;
            }
        }
        self.qweather_host = host;
        self.qweather_key = self.qweather_key.trim().to_string();
        self.weather_source = match self.weather_source.trim() {
            "qweather" => "qweather".to_string(),
            "open-meteo" => "open-meteo".to_string(),
            _ => "auto".to_string(),
        };

        self.ai_base_url = self.ai_base_url.trim().trim_end_matches('/').to_string();
        self.ai_api_key = self.ai_api_key.trim().to_string();
        self.ai_model = self.ai_model.trim().to_string();
        self.ai_system_prompt = self.ai_system_prompt.trim().to_string();
        self.ai_trigger_prefix = self.ai_trigger_prefix.trim().to_string();
        self.ai_history_turns = self.ai_history_turns.min(20);
        self.ai_groups = clean_group_list(self.ai_groups);

        self.welcome_text = self.welcome_text.trim().to_string();
        if self.welcome_text.is_empty() {
            self.welcome_text = default_welcome_text();
        }
        self.welcome_groups = clean_group_list(self.welcome_groups);

        let mut seen_blk = std::collections::HashSet::new();
        self.blocked_senders = self
            .blocked_senders
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .filter(|s| seen_blk.insert(s.clone()))
            .collect();

        self
    }

    /// 和风的 API Host 和 API Key 都填了才算可用。
    pub fn qweather_ready(&self) -> bool {
        !self.qweather_host.is_empty() && !self.qweather_key.is_empty()
    }

    /// 这次天气查询要不要用和风：自动模式下填了和风凭据就优先用和风。
    pub fn use_qweather(&self) -> bool {
        match self.weather_source.as_str() {
            "qweather" => true,
            "open-meteo" => false,
            _ => self.qweather_ready(),
        }
    }

    /// 判断发送者是否在黑名单中（匹配 wxid 或昵称，忽略大小写）。
    pub fn is_sender_blocked(&self, sender_id: &str, sender_name: &str) -> bool {
        if self.blocked_senders.is_empty() {
            return false;
        }
        let sid = sender_id.trim();
        let sname = sender_name.trim();
        self.blocked_senders.iter().any(|b| {
            let b = b.trim();
            !b.is_empty()
                && ((!sid.is_empty() && b.eq_ignore_ascii_case(sid))
                    || (!sname.is_empty() && b.eq_ignore_ascii_case(sname)))
        })
    }
}

pub fn load_settings(path: &Path) -> Settings {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Settings>(&text)
            .map(|s| s.normalized())
            .unwrap_or_default(),
        Err(_) => Settings::default(),
    }
}

pub fn save_settings(path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("保存设置失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_cleans_qweather_fields() {
        let s = Settings {
            cooldown_ms: 999_999,
            group_only: true,
            weather_source: " qweather ".to_string(),
            qweather_host: " https://abc123.re.qweatherapi.com/ ".to_string(),
            qweather_key: "  KEY  ".to_string(),
            ..Default::default()
        }
        .normalized();
        assert_eq!(s.cooldown_ms, 60_000);
        assert_eq!(s.weather_source, "qweather");
        assert_eq!(s.qweather_host, "abc123.re.qweatherapi.com");
        assert_eq!(s.qweather_key, "KEY");
        assert!(s.qweather_ready());
        assert!(s.use_qweather());
    }

    #[test]
    fn auto_source_uses_qweather_only_when_credentials_ready() {
        let mut s = Settings::default();
        s.weather_source = "auto".into();
        s.qweather_host = "h.example.com".into();
        s.qweather_key = "k".into();
        assert!(s.use_qweather());
        s.qweather_key.clear();
        assert!(!s.use_qweather());
        s.weather_source = "open-meteo".into();
        s.qweather_key = "k".into();
        assert!(!s.use_qweather());
        s.weather_source = "qweather".into();
        assert!(s.use_qweather());
    }

    #[test]
    fn blocked_sender_matches_id_or_name() {
        let s = Settings {
            blocked_senders: vec!["wxid_bot1".into(), "广告号".into()],
            ..Default::default()
        }
        .normalized();
        assert!(s.is_sender_blocked("wxid_bot1", "普通人"));
        assert!(s.is_sender_blocked("wxid_other", "广告号"));
        assert!(!s.is_sender_blocked("wxid_other", "小明"));
    }
}
