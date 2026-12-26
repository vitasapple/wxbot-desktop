//! 机器人设置：每群回复冷却、是否只回复群聊。存 app data 目录下的 settings.json。

use std::path::Path;

use serde::{Deserialize, Serialize};

fn default_cooldown() -> u64 {
    1200
}

fn default_true() -> bool {
    true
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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cooldown_ms: default_cooldown(),
            group_only: true,
        }
    }
}

impl Settings {
    pub fn normalized(mut self) -> Settings {
        self.cooldown_ms = self.cooldown_ms.min(60_000);
        self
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