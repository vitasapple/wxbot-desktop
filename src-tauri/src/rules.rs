//! 回复规则：数据结构、匹配、模板渲染、接口结果提取与本地 JSON 持久化。
//! 规则动作分两种：static（固定文本回复）/ api（调用 HTTP 接口并把返回值作为回复）。

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

fn default_true() -> bool {
    true
}

fn default_match() -> String {
    "contains".to_string()
}

fn default_action() -> String {
    "static".to_string()
}

fn default_method() -> String {
    "GET".to_string()
}

fn default_timeout() -> u64 {
    8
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

/// 接口回复的配置。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ApiConfig {
    /// 接口地址，支持占位符（如 https://api.x.com/weather?city={keyword}）
    #[serde(default)]
    pub url: String,
    /// GET / POST
    #[serde(default = "default_method")]
    pub method: String,
    /// 请求体模板（POST 时发送；渲染后是合法 JSON 就按 JSON 发，否则按纯文本发）
    #[serde(default)]
    pub body: String,
    /// 从 JSON 响应中取哪个字段作为回复（点号路径，如 data.text）；留空则用整个响应文本
    #[serde(default)]
    pub result_path: String,
    /// 请求超时（秒，1~30）
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    /// 接口失败/取不到结果时的兜底回复，留空则不回复
    #[serde(default)]
    pub fallback: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Rule {
    #[serde(default)]
    pub id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 命中后的动作：static 固定回复 / api 调接口回复
    #[serde(default = "default_action")]
    pub action: String,
    /// 匹配方式：contains（包含关键词）/ exact（完全相等）/ regex（正则）
    #[serde(rename = "match", default = "default_match")]
    pub match_mode: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    /// 固定回复内容（action = static 时使用），支持 {keyword} {text} {sender} {group} 占位符
    #[serde(default)]
    pub reply: String,
    /// 接口配置（action = api 时使用）
    #[serde(default)]
    pub api: ApiConfig,
}

/// 模板渲染上下文：一次消息命中的关键词、完整文本、发送者、会话 ID（群 ID）。
pub struct RenderCtx<'a> {
    pub keyword: &'a str,
    pub text: &'a str,
    pub sender: &'a str,
    pub group: &'a str,
}

/// 把模板里的占位符替换成实际值。
pub fn render_template(template: &str, ctx: &RenderCtx) -> String {
    template
        .replace("{keyword}", ctx.keyword)
        .replace("{text}", ctx.text)
        .replace("{sender}", ctx.sender)
        .replace("{group}", ctx.group)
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
        if self.keywords.is_empty() {
            return Err(format!("第 {} 条规则：关键词不能为空", index + 1));
        }
        if self.action.trim().is_empty() {
            self.action = "static".to_string();
        }
        if self.action != "static" && self.action != "api" {
            return Err(format!("第 {} 条规则：不支持的动作「{}」", index + 1, self.action));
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

        if self.action == "static" {
            self.reply = self.reply.trim().to_string();
            if self.reply.is_empty() {
                return Err(format!("第 {} 条规则：回复内容不能为空", index + 1));
            }
        } else {
            // api 动作
            self.api.url = self.api.url.trim().to_string();
            if self.api.url.is_empty() {
                return Err(format!("第 {} 条规则：接口地址不能为空", index + 1));
            }
            let lower = self.api.url.to_lowercase();
            if !(lower.starts_with("http://") || lower.starts_with("https://")) {
                return Err(format!("第 {} 条规则：接口地址要以 http:// 或 https:// 开头", index + 1));
            }
            self.api.method = self.api.method.trim().to_uppercase();
            if self.api.method.is_empty() {
                self.api.method = "GET".to_string();
            }
            if self.api.method != "GET" && self.api.method != "POST" {
                return Err(format!("第 {} 条规则：请求方法只支持 GET / POST", index + 1));
            }
            if self.api.timeout_secs == 0 {
                self.api.timeout_secs = default_timeout();
            }
            self.api.timeout_secs = self.api.timeout_secs.clamp(1, 30);
            self.api.result_path = self.api.result_path.trim().to_string();
            self.api.fallback = self.api.fallback.trim().to_string();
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
}

/// 按点号路径从 JSON 响应中取值（支持对象键和数组下标，如 data.list.0.text）。
/// 取到空字符串 / null 视为没取到。
pub fn extract_result(value: &Value, path: &str) -> Option<String> {
    let path = path.trim();
    let path = if let Some(p) = path.strip_prefix("$.") {
        p
    } else if let Some(p) = path.strip_prefix('$') {
        p
    } else {
        path
    };
    let mut current = value;
    if !path.trim().is_empty() {
        for part in path.split('.') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            current = match current {
                Value::Object(map) => map.get(part)?,
                Value::Array(list) => {
                    let idx: usize = part.parse().ok()?;
                    list.get(idx)?
                }
                _ => return None,
            };
        }
    }
    match current {
        Value::Null => None,
        Value::String(s) => {
            let t = s.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        }
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Array(_) | Value::Object(_) => Some(current.to_string()),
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
            action: "static".to_string(),
            match_mode: mode.to_string(),
            keywords: kws.iter().map(|s| s.to_string()).collect(),
            reply: reply.to_string(),
            api: ApiConfig::default(),
        }
    }

    fn api_rule(url: &str) -> Rule {
        Rule {
            id: String::new(),
            enabled: true,
            action: "api".to_string(),
            match_mode: "contains".to_string(),
            keywords: vec!["天气".to_string()],
            reply: String::new(),
            api: ApiConfig {
                url: url.to_string(),
                method: "get".to_string(),
                body: String::new(),
                result_path: "data.text".to_string(),
                timeout_secs: 0,
                fallback: String::new(),
            },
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
        let r = rule("contains", &["天气"], "hi {sender} 查的是 {keyword}，原话：{text}");
        let ctx = RenderCtx {
            keyword: "天气",
            text: "今天天气",
            sender: "wxid_x",
            group: "123@chatroom",
        };
        assert_eq!(render_template(&r.reply, &ctx), "hi wxid_x 查的是 天气，原话：今天天气");
    }

    #[test]
    fn normalize_static_requires_reply() {
        let r = rule("contains", &["天气"], "  ");
        assert!(r.normalized(0).is_err());
        let r = rule("contains", &["天气"], "123");
        assert!(r.normalized(0).is_ok());
    }

    #[test]
    fn normalize_api_rule() {
        let r = api_rule("https://example.com/weather").normalized(0).unwrap();
        assert_eq!(r.api.method, "GET");
        assert_eq!(r.api.timeout_secs, 8);
        assert!(api_rule("example.com").normalized(0).is_err());
        assert!(api_rule("ftp://x").normalized(0).is_err());
    }

    #[test]
    fn extract_result_paths() {
        let v: Value =
            serde_json::from_str(r#"{"data":{"text":"今天晴","list":[{"t":"a"},{"t":"b"}]},"code":0}"#).unwrap();
        assert_eq!(extract_result(&v, "data.text"), Some("今天晴".to_string()));
        assert_eq!(extract_result(&v, "$.data.list.1.t"), Some("b".to_string()));
        assert_eq!(extract_result(&v, "code"), Some("0".to_string()));
        assert_eq!(extract_result(&v, "data.missing"), None);
        assert_eq!(extract_result(&v, "data.text.deep"), None);
    }
}