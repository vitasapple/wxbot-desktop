//! 回复规则：数据结构、匹配、模板渲染、接口结果解析与本地 JSON 持久化。
//! 规则动作分两种：static（固定回复：文本/图片（可多条）/链接卡片/名片/合并转发）/ api（调用 HTTP 接口并把返回值作为回复）。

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

fn default_reply_type() -> String {
    "text".to_string()
}

fn default_chance() -> u8 {
    100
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

/// 图片回复：文件路径或 http(s) 链接；多行表示发多条（多张图片）。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaReply {
    #[serde(default)]
    pub source: String,
}

/// 分享链接卡片回复。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct LinkReply {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub thumbnail_url: String,
}

/// 联系人名片回复。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct CardReply {
    /// "self" 表示自己，或 wxid_xxx 联系人、gh_xxx 公众号
    #[serde(default)]
    pub contact_id: String,
}

/// 合并转发（聊天记录卡片 / 折叠消息）：把私聊引用保存的素材卡片原样转发到群里。
/// 素材由管理员私聊机器人，引用一张聊天记录卡片并发送 `存%名称` 保存；`删%名称` 或在软件里删除。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ForwardReply {
    /// 素材名称（对应私聊里 `存%名称` 的名称，如 资料）
    #[serde(default)]
    pub alias: String,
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
    /// 适用群聊：空 = 所有已启用机器人的群；填了群 ID 就只在这些群生效
    #[serde(default)]
    pub groups: Vec<String>,
    /// 固定回复类型：text 文本 / image 图片（可多条）/ link 链接 / card 名片 / forward 合并转发（折叠消息）
    #[serde(rename = "replyType", alias = "reply_type", default)]
    pub reply_type: String,
    /// 文本回复内容（replyType = text 时使用），支持 {keyword} {text} {sender} {group} 占位符
    #[serde(default)]
    pub reply: String,
    /// 图片回复（replyType = image 时使用，多行=多张）
    #[serde(default)]
    pub media: MediaReply,
    /// 链接卡片回复（replyType = link 时使用）
    #[serde(default)]
    pub link: LinkReply,
    /// 名片回复（replyType = card 时使用）
    #[serde(default)]
    pub card: CardReply,
    /// 合并转发（replyType = forward 时使用）
    #[serde(default)]
    pub forward: ForwardReply,
    /// 接口配置（action = api 时使用）
    #[serde(default)]
    pub api: ApiConfig,
    /// 是否为内置任务（内置任务表里的任务会随应用一起发布，默认全部开启并自动回复）
    #[serde(default)]
    pub builtin: bool,
    /// 内置任务的展示名（如「群规」「官网」），普通规则为空
    #[serde(default)]
    pub title: String,
    /// 单条规则冷却时间（秒，0 表示不额外限制）
    #[serde(rename = "cooldownSecs", alias = "cooldown_secs", default)]
    pub cooldown_secs: u64,
    /// 触发概率（1~100，默认 100 表示必触发）
    #[serde(rename = "replyChance", alias = "reply_chance", default = "default_chance")]
    pub reply_chance: u8,
}

/// 模板渲染上下文：一次消息命中的关键词、完整文本、发送者、发送者昵称、会话 ID（群 ID）。
pub struct RenderCtx<'a> {
    pub keyword: &'a str,
    pub text: &'a str,
    pub sender: &'a str,
    pub sender_name: &'a str,
    pub group: &'a str,
}

/// 把模板里的占位符替换成实际值。
pub fn render_template(template: &str, ctx: &RenderCtx) -> String {
    template
        .replace("{keyword}", ctx.keyword)
        .replace("{text}", ctx.text)
        .replace("{sender_name}", ctx.sender_name)
        .replace("{sender}", ctx.sender)
        .replace("{group}", ctx.group)
}

/// 把多行文本拆成去空行后的列表（多条图片/多个链接等）。
pub fn split_lines(raw: &str) -> Vec<String> {
    raw.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect()
}

pub fn reply_type_label(kind: &str) -> &'static str {
    match kind {
        "image" => "图片",
        "link" => "链接",
        "card" => "名片",
        "forward" => "合并转发",
        _ => "文本",
    }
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
        // 适用群聊：只保留合法群 ID 并去重
        {
            let mut seen = std::collections::HashSet::new();
            self.groups = self
                .groups
                .into_iter()
                .map(|g| g.trim().to_string())
                .filter(|g| !g.is_empty() && g.ends_with("@chatroom"))
                .filter(|g| seen.insert(g.clone()))
                .collect();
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
        self.title = self.title.trim().to_string();
        self.cooldown_secs = self.cooldown_secs.min(86_400);
        if self.reply_chance == 0 {
            self.reply_chance = 100;
        } else {
            self.reply_chance = self.reply_chance.min(100);
        }

        if self.action == "static" {
            self.reply_type = self.reply_type.trim().to_lowercase();
            if self.reply_type.is_empty() {
                self.reply_type = default_reply_type();
            }
            match self.reply_type.as_str() {
                "text" => {
                    self.reply = self.reply.trim().to_string();
                    if self.reply.is_empty() {
                        return Err(format!("第 {} 条规则：回复内容不能为空", index + 1));
                    }
                }
                "image" => {
                    self.media.source = self.media.source.trim().to_string();
                    if self.media.source.is_empty() {
                        return Err(format!("第 {} 条规则：请填写图片的文件路径或链接", index + 1));
                    }
                }
                "voice" | "video" => {
                    return Err(format!(
                        "第 {} 条规则：v0.4.0 起不再支持语音/视频回复，请删除这条规则或改成 文本 / 图片 / 链接 / 名片",
                        index + 1
                    ));
                }
                "link" => {
                    self.link.url = self.link.url.trim().to_string();
                    self.link.title = self.link.title.trim().to_string();
                    self.link.description = self.link.description.trim().to_string();
                    self.link.thumbnail_url = self.link.thumbnail_url.trim().to_string();
                    if self.link.url.is_empty() {
                        return Err(format!("第 {} 条规则：链接地址不能为空", index + 1));
                    }
                    if !is_http_url(&self.link.url) {
                        return Err(format!("第 {} 条规则：链接地址要以 http:// 或 https:// 开头", index + 1));
                    }
                    if self.link.title.is_empty() {
                        return Err(format!("第 {} 条规则：链接标题不能为空", index + 1));
                    }
                    if !self.link.thumbnail_url.is_empty() && !is_http_url(&self.link.thumbnail_url) {
                        return Err(format!(
                            "第 {} 条规则：封面图地址要以 http:// 或 https:// 开头",
                            index + 1
                        ));
                    }
                }
                "card" => {
                    self.card.contact_id = self.card.contact_id.trim().to_string();
                    if self.card.contact_id.is_empty() {
                        return Err(format!(
                            "第 {} 条规则：请填写要分享的联系人 ID（填 self 表示自己）",
                            index + 1
                        ));
                    }
                }
                "forward" => {
                    let alias = self.forward.alias.trim().trim_start_matches('%').trim().to_string();
                    self.forward.alias = alias;
                    if self.forward.alias.is_empty() {
                        return Err(format!(
                            "第 {} 条规则：请填写素材名称（先私聊机器人，引用一张聊天记录卡片并发送 存%名称 来保存素材）",
                            index + 1
                        ));
                    }
                }
                other => {
                    return Err(format!(
                        "第 {} 条规则：不支持的回复类型「{}」",
                        index + 1,
                        other
                    ))
                }
            }
        } else {
            // api 动作
            self.reply_type = default_reply_type();
            self.api.url = self.api.url.trim().to_string();
            if self.api.url.is_empty() {
                return Err(format!("第 {} 条规则：接口地址不能为空", index + 1));
            }
            if !is_http_url(&self.api.url) {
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

    /// 这条规则是否适用于某个会话：没有指定群聊时对所有已启用的群生效。
    pub fn in_scope(&self, thread: &str) -> bool {
        self.groups.is_empty() || self.groups.iter().any(|g| g == thread)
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

pub fn is_http_url(url: &str) -> bool {
    let lower = url.trim().to_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// 按点号路径从 JSON 响应中取值（支持对象键和数组下标，如 data.list.0.text）。
/// 取到空字符串 / null 视为没取到。
pub fn extract_result(value: &Value, path: &str) -> Option<String> {
    let current = value_at_path(value, path)?;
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

/// 按点号路径取原始 JSON 值（不像 extract_result 那样把对象/数组转成字符串）。
pub fn value_at_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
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
    Some(current)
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
/// 例："@wxbot 天气" -> "天气"；"@群友A @群友B 天气" -> "天气"。
pub fn strip_leading_mentions(text: &str) -> String {
    let mut s = text.trim_start_matches(|c: char| c.is_whitespace());
    while let Some(rest) = s.strip_prefix('@') {
        // 找到 @名字 后面的第一个空白（普通空格、U+2005、换行等）
        match rest.find(|c: char| c.is_whitespace()) {
            Some(i) => {
                s = rest[i..].trim_start_matches(|c: char| c.is_whitespace());
            }
            None => return String::new(),
        }
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_rule(action: &str) -> Rule {
        Rule {
            id: String::new(),
            enabled: true,
            action: action.to_string(),
            match_mode: "contains".to_string(),
            keywords: vec!["天气".to_string()],
            groups: Vec::new(),
            reply_type: "text".to_string(),
            reply: String::new(),
            media: MediaReply::default(),
            link: LinkReply::default(),
            card: CardReply::default(),
            forward: ForwardReply::default(),
            api: ApiConfig::default(),
            builtin: false,
            title: String::new(),
            cooldown_secs: 0,
            reply_chance: 100,
        }
    }

    fn rule(mode: &str, kws: &[&str], reply: &str) -> Rule {
        let mut r = base_rule("static");
        r.match_mode = mode.to_string();
        r.keywords = kws.iter().map(|s| s.to_string()).collect();
        r.reply = reply.to_string();
        r
    }

    fn api_rule(url: &str) -> Rule {
        let mut r = base_rule("api");
        r.reply_type = String::new();
        r.api = ApiConfig {
            url: url.to_string(),
            method: "get".to_string(),
            body: String::new(),
            result_path: "data.text".to_string(),
            timeout_secs: 0,
            fallback: String::new(),
        };
        r
    }

    #[test]
    fn groups_scope_and_normalize() {
        let mut r = rule("contains", &["天气"], "123");
        // 没指定群：对所有群生效
        assert!(r.in_scope("a@chatroom"));
        r.groups = vec![" a@chatroom ".to_string(), "b@chatroom".to_string(), "a@chatroom".to_string(), "bad".to_string()];
        let ok = r.normalized(0).unwrap();
        assert_eq!(ok.groups, vec!["a@chatroom".to_string(), "b@chatroom".to_string()]);
        assert!(ok.in_scope("a@chatroom"));
        assert!(ok.in_scope("b@chatroom"));
        assert!(!ok.in_scope("c@chatroom"));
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
        let r = rule("regex", &["^今.*气$"], "123");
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
        let r = rule("contains", &["天气"], "hi {sender_name}({sender}) 查的是 {keyword}，原话：{text}");
        let ctx = RenderCtx {
            keyword: "天气",
            text: "今天天气",
            sender: "wxid_x",
            sender_name: "小明",
            group: "123@chatroom",
        };
        assert_eq!(render_template(&r.reply, &ctx), "hi 小明(wxid_x) 查的是 天气，原话：今天天气");
    }

    #[test]
    fn normalize_static_text_requires_reply() {
        let r = rule("contains", &["天气"], "  ");
        assert!(r.normalized(0).is_err());
        let r = rule("contains", &["天气"], "123");
        let ok = r.normalized(0).unwrap();
        assert_eq!(ok.reply_type, "text");
    }

    #[test]
    fn normalize_media_rules() {
        let mut img = base_rule("static");
        img.reply_type = "image".to_string();
        assert!(img.clone().normalized(0).is_err());
        img.media.source = " C:\\pics\\a.jpg \n C:\\pics\\b.jpg ".to_string();
        let ok = img.normalized(0).unwrap();
        assert_eq!(ok.reply_type, "image");
        assert_eq!(split_lines(&ok.media.source).len(), 2);

        // v0.4.0 起不再支持语音/视频
        let mut voice = base_rule("static");
        voice.reply_type = "voice".to_string();
        voice.media.source = "C:\\a.mp3".to_string();
        assert!(voice.normalized(0).is_err());

        let mut video = base_rule("static");
        video.reply_type = "video".to_string();
        video.media.source = "C:\\a.mp4".to_string();
        assert!(video.normalized(0).is_err());

        let mut bad = base_rule("static");
        bad.reply_type = "sticker".to_string();
        assert!(bad.normalized(0).is_err());
    }

    #[test]
    fn normalize_link_and_card_rules() {
        let mut link = base_rule("static");
        link.reply_type = "link".to_string();
        link.link.url = "ftp://x".to_string();
        link.link.title = "标题".to_string();
        assert!(link.clone().normalized(0).is_err());
        link.link.url = " https://example.com/a ".to_string();
        let ok = link.clone().normalized(0).unwrap();
        assert_eq!(ok.link.url, "https://example.com/a");
        link.link.title = "  ".to_string();
        assert!(link.normalized(0).is_err());

        let mut card = base_rule("static");
        card.reply_type = "card".to_string();
        assert!(card.clone().normalized(0).is_err());
        card.card.contact_id = " self ".to_string();
        let ok = card.normalized(0).unwrap();
        assert_eq!(ok.card.contact_id, "self");
    }

    #[test]
    fn normalize_forward_rules() {
        let mut f = base_rule("static");
        f.reply_type = "forward".to_string();
        // 素材名称为空 → 报错
        assert!(f.clone().normalized(0).is_err());
        f.forward.alias = " 资料 ".to_string();
        let ok = f.clone().normalized(0).unwrap();
        assert_eq!(ok.forward.alias, "资料");
        // 误写成「%资料」也自动去掉前导 %
        f.forward.alias = "%资料".to_string();
        assert_eq!(f.normalized(0).unwrap().forward.alias, "资料");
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
        assert_eq!(value_at_path(&v, "data.text"), Some(&Value::String("今天晴".to_string())));
    }
}