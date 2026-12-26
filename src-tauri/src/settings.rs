//! 机器人设置：每群回复冷却、是否只回复群聊、天气数据源。存 app data 目录下的 settings.json。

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
    /// 天气数据源：auto（填了和风凭据就用和风，否则 Open-Meteo）/ qweather / open-meteo
    #[serde(default = "default_weather_source")]
    pub weather_source: String,
    /// 和风天气 API Host（控制台-设置 里查看，如 abc123.re.qweatherapi.com）
    #[serde(default = "default_qweather_host")]
    pub qweather_host: String,
    /// 和风天气 API KEY（请求头 X-QW-Api-Key）
    #[serde(default = "default_qweather_key")]
    pub qweather_key: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cooldown_ms: default_cooldown(),
            group_only: true,
            weather_source: default_weather_source(),
            qweather_host: default_qweather_host(),
            qweather_key: default_qweather_key(),
        }
    }
}

impl Settings {
    pub fn normalized(mut self) -> Settings {
        self.cooldown_ms = self.cooldown_ms.min(60_000);
        // 把用户手动修复的写法归一：去掉首尾空格 / 末尾斜杠 / https:// 前缀；直接粘贴 URL 也不报错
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
}
