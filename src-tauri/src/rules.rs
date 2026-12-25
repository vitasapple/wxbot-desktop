//! 回复规则：数据结构、匹配、渲染与本地 JSON 持久化。
//! 第二版要接入「调用接口再回复」时，只需在 Rule 上增加动作字段并在匹配后分发即可。

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_match() -> String {
    "contains".to_string()
}

static ID_SEQ: AtomicU64 = AtomicU64::new(1);

fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn new_id() -> String {
    format!("r{}-{}", unix_millis(), ID_SEQ.fetch_add(1, Ordering::Relaxed))
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Rule {
    #[serde(default)]
    pub id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 匹配方式：contains（包含关键词）/ exact（完全相等）/ regex（正则）
    #[serde(rename = "match", default = "default_match")]
    pub match_mode: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub reply: String,
}

impl Rule {
    /// 清洗并校验一条规则（由前端整表保存时调用）。
    pub fn normalized(mut self, index: usize) -> Result<Rule, String> {
        self.keywords = self
            .keywords
            .into_iter()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .collect();
        self.reply = self.reply.trim().to_string();
        if self.keywords.is_empty() {
            return Err(format!("第 {} 条规则：关键词不能为空", index + 1));
        }
        if self.reply.is_empty() {
            return Err(format!("第 {} 条规则：回复内容不能为空", index + 1));
        }
        match self.match_mode.as_str() {
            "contains" | "exact" => {}
            "regex" => {
                for k in &self.keywords {
                    regex::Regex::new(k)
                        .map_err(|e| format!("第 {} 条规则：正则「{}」写法有误：{e}", index + 1, k))?;
                }
            }
            other => return Err(format!("第 {} 条规则：不支持的匹配方式「{}」", index + 1, other)),
        }
        if self.id.trim().is_empty() {
            self.id = new_id();
        }
        Ok(self)
    }

    /// 判断消息文本是否命中；命中则返回命中的关键词/匹配片段。
    pub fn matches(&self, text: &str) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        match self.match_mode.as_str() {
            "exact" => {
                let low = text.to_lowercase();
                self.keywords
                    .iter()
                    .find(|k| low == k.trim().to_lowercase())
                    .cloned()
            }
            "regex" => {
                for k in &self.keywords {
                    if let Ok(re) = regex::RegexBuilder::new(k).case_insensitive(true).build() {
                        if let Some(m) = re.find(text) {
                            return Some(m.as_str().to_string());
                        }
                    }
                }
                None
            }
            // contains（默认）
            _ => {
                let low = text.to_lowercase();
                self.keywords
                    .iter()
                    .find(|k| !k.trim().is_empty() && low.contains(&k.trim().to_lowercase()))
                    .cloned()
            }
        }
    }

    /// 渲染回复内容，支持 {keyword}、{sender} 占位符。
    pub fn render(&self, keyword: &str, sender: &str) -> String {
        self.reply
            .replace("{keyword}", keyword)
            .replace("{sender}", sender)
    }
}

pub fn load_rules(path: &Path) -> Vec<Rule> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Vec<Rule>>(&text).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

pub fn save_rules(path: &Path, rules: &[Rule]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(rules).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("保存规则失败：{e}"))
}

/// 去掉消息开头的 @某人（微信里 @ 后面可能跟普通空格或 U+2005）。
pub fn strip_leading_mentions(text: &str) -> String {
    let trimmed = text.trim();
    if let Ok(re) = regex::Regex::new(r"^(?:\s*@[^\s\u{2005}]+(?=[\s\u{2005}]|$)[\s\u{2005}]*)+") {
        return re.replace(trimmed, "").trim().to_string();
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(mode: &str, kws: &[&str], reply: &str) -> Rule {
        Rule {
            id: String::new(),
            enabled: true,
            match_mode: mode.to_string(),
            keywords: kws.iter().map(|s| s.to_string()).collect(),
            reply: reply.to_string(),
        }
    }

    #[test]
    fn contains_match() {
        let r = rule("contains", &["天气"], "123");
        assert_eq!(r.matches("今天天气怎么样"), Some("天气".to_string()));
        assert_eq!(r.matches("你好"), None);
    }

    #[test]
    fn exact_and_regex() {
        let r = rule("exact", &["天气"], "123");
        assert_eq!(r.matches(" 天气 "), Some("天气".to_string()));
        assert_eq!(r.matches("今天天气"), None);
        let r = rule("regex", &["^天.*气$"], "123");
        assert_eq!(r.matches("今天气"), Some("今天气".to_string()));
    }

    #[test]
    fn disabled_rule_never_matches() {
        let mut r = rule("contains", &["天气"], "123");
        r.enabled = false;
        assert_eq!(r.matches("天气"), None);
    }

    #[test]
    fn strip_mentions() {
        assert_eq!(strip_leading_mentions("@wxbot 天气"), "天气");
        assert_eq!(strip_leading_mentions("  \u{2005}@机器人\u{2005}天气"), "天气");
        assert_eq!(strip_leading_mentions("今天天气"), "今天天气");
    }

    #[test]
    fn render_placeholders() {
        let r = rule("contains", &["天气"], "hi {sender} 查的是 {keyword}");
        assert_eq!(r.render("天气", "wxid_x"), "hi wxid_x 查的是 天气");
    }
}