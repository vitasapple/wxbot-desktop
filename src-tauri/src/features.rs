//! 内置玩法 & 常用功能：一组免费接口 + 本地暖群小游戏，每个功能都有单独开关（features.json）。
//! 只在「群聊」页已启用机器人的群里生效。

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::daemon::{enc, Daemon};
use crate::AppState;

// ---------------------------------------------------------------------------
// 功能目录与开关存储
// ---------------------------------------------------------------------------

struct Meta {
    id: &'static str,
    name: &'static str,
    emoji: &'static str,
    /// tool = 常用工具，fun = 暖群玩法
    category: &'static str,
    desc: &'static str,
    keywords: &'static [&'static str],
    example: &'static str,
    /// 是否需要访问外部网络
    online: bool,
}

const CATALOG: &[Meta] = &[
    Meta {
        id: "weather",
        name: "天气查询",
        emoji: "🌤️",
        category: "tool",
        desc: "查今天天气和穿衣建议（Open-Meteo + OpenStreetMap 免费接口，不用申请 Key，县级市如晋江、石狮也能查）。发「天气 北京」「晋江天气」或「北京天气」；只发「天气」会按机器人所在电脑的 IP 定位当前城市。",
        keywords: &["天气", "天气 北京", "北京天气"],
        example: "天气 北京 / 北京天气 / 天气",
        online: true,
    },
    Meta {
        id: "hitokoto",
        name: "一言 / 金句",
        emoji: "💬",
        category: "tool",
        desc: "随机来一句动漫、名言或鸡汤金句（hitokoto.cn 免费接口），适合日常暖场。",
        keywords: &["一言", "金句", "语录"],
        example: "一言",
        online: true,
    },
    Meta {
        id: "cat",
        name: "随机猫猫图",
        emoji: "🐱",
        category: "fun",
        desc: "随机发一张猫猫图（thecatapi.com 免费接口），群里冷场时来一张。",
        keywords: &["猫猫", "来只猫", "吸猫"],
        example: "猫猫",
        online: true,
    },
    Meta {
        id: "dog",
        name: "随机狗狗图",
        emoji: "🐶",
        category: "fun",
        desc: "随机发一张狗狗图（dog.ceo 免费接口），和猫猫图凑成一对。",
        keywords: &["狗狗", "来只狗", "撸狗"],
        example: "狗狗",
        online: true,
    },
    Meta {
        id: "checkin",
        name: "每日签到 + 排行榜",
        emoji: "📅",
        category: "fun",
        desc: "群友每天发「签到」或「打卡」记一次，自动算连续签到天数和今天第几个签到；发「签到排行」看本群榜单。数据只存在本机。",
        keywords: &["签到", "打卡", "签到排行"],
        example: "签到 / 打卡 / 签到排行",
        online: false,
    },
    Meta {
        id: "fortune",
        name: "今日运势",
        emoji: "🔮",
        category: "fun",
        desc: "每天给群友生成一条专属运势（大吉 / 中吉…、幸运色、幸运数字、宜忌）。同一个人当天结果固定，纯本地随机。",
        keywords: &["运势", "今日运势", "抽签"],
        example: "今日运势",
        online: false,
    },
    Meta {
        id: "compliment",
        name: "夸夸 / 彩虹屁",
        emoji: "🌈",
        category: "fun",
        desc: "随机来一句彩虹屁夸夸群友，活跃气氛不冷场。",
        keywords: &["夸我", "夸夸", "彩虹屁"],
        example: "夸我",
        online: false,
    },
    Meta {
        id: "answer",
        name: "答案之书",
        emoji: "📖",
        category: "fun",
        desc: "心里想个问题，发「答案之书」或「答案之书 问题」，随机翻出一个答案。纯本地随机。",
        keywords: &["答案之书"],
        example: "答案之书 今天适合早睡吗",
        online: false,
    },
    Meta {
        id: "choose",
        name: "帮我选 / 吃什么",
        emoji: "🎲",
        category: "fun",
        desc: "选择困难症救星：发「帮我选 火锅 烧烤 麻辣烫」随机替你选一个；发「吃什么 / 吃啥」随机推荐今天吃啥。",
        keywords: &["帮我选", "吃什么", "吃啥"],
        example: "帮我选 火锅 烧烤 麻辣烫 / 吃什么",
        online: false,
    },
    Meta {
        id: "joke",
        name: "冷笑话",
        emoji: "🧊",
        category: "fun",
        desc: "随机讲一个冷笑话，内置在软件里不联网。",
        keywords: &["冷笑话", "讲个笑话"],
        example: "冷笑话",
        online: false,
    },
];

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FeatureInfo {
    pub id: String,
    pub name: String,
    pub emoji: String,
    pub category: String,
    pub desc: String,
    pub keywords: Vec<String>,
    pub example: String,
    pub online: bool,
    pub enabled: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FeatureStore {
    /// 功能 id → 是否开启（没记录过的功能默认关闭）
    #[serde(default)]
    pub enabled: HashMap<String, bool>,
}

impl FeatureStore {
    pub fn is_on(&self, id: &str) -> bool {
        self.enabled.get(id).copied().unwrap_or(false)
    }

    pub fn set(&mut self, id: &str, on: bool) {
        self.enabled.insert(id.to_string(), on);
    }
}

pub fn load_features(path: &Path) -> FeatureStore {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<FeatureStore>(&text).unwrap_or_default(),
        Err(_) => FeatureStore::default(),
    }
}

pub fn save_features(path: &Path, store: &FeatureStore) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("保存内置玩法设置失败：{e}"))
}

pub fn catalog(store: &FeatureStore) -> Vec<FeatureInfo> {
    CATALOG
        .iter()
        .map(|m| FeatureInfo {
            id: m.id.to_string(),
            name: m.name.to_string(),
            emoji: m.emoji.to_string(),
            category: m.category.to_string(),
            desc: m.desc.to_string(),
            keywords: m.keywords.iter().map(|k| k.to_string()).collect(),
            example: m.example.to_string(),
            online: m.online,
            enabled: store.is_on(m.id),
        })
        .collect()
}

pub fn set_feature(store: &mut FeatureStore, id: &str, on: bool) -> Result<(), String> {
    if !CATALOG.iter().any(|m| m.id == id) {
        return Err(format!("没有这个内置玩法：{id}"));
    }
    store.set(id, on);
    Ok(())
}

pub fn set_all(store: &mut FeatureStore, on: bool) {
    for m in CATALOG {
        store.set(m.id, on);
    }
}

// ---------------------------------------------------------------------------
// 签到数据（checkins.json）
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct CheckinUser {
    #[serde(default)]
    pub name: String,
    /// 最近一次签到的北京时间天数（1970-01-01 起）
    #[serde(default)]
    pub last_day: u32,
    #[serde(default)]
    pub streak: u32,
    #[serde(default)]
    pub total: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CheckinStore {
    /// 群 ID → (发送者 ID → 签到记录)
    #[serde(default)]
    pub groups: HashMap<String, HashMap<String, CheckinUser>>,
}

pub fn load_checkins(path: &Path) -> CheckinStore {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<CheckinStore>(&text).unwrap_or_default(),
        Err(_) => CheckinStore::default(),
    }
}

pub fn save_checkins(path: &Path, store: &CheckinStore) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("保存签到数据失败：{e}"))
}

// ---------------------------------------------------------------------------
// 触发匹配（只看文本 + 开关，不联网）
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
pub enum FeatureRequest {
    Menu,
    Weather(String),
    Hitokoto,
    Cat,
    Dog,
    Checkin,
    CheckinRank,
    Fortune,
    Compliment,
    Answer(String),
    Choose(Vec<String>),
    Eat,
    Joke,
}

pub struct FeatureHit {
    pub id: &'static str,
    pub title: &'static str,
    pub request: FeatureRequest,
}

fn hit(id: &'static str, title: &'static str, request: FeatureRequest) -> Option<FeatureHit> {
    Some(FeatureHit { id, title, request })
}

/// 判断消息是否触发某个内置玩法（按目录顺序，命中第一个就停止）。
pub fn match_feature(store: &FeatureStore, text: &str) -> Option<FeatureHit> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    // 「功能」菜单始终可用：列出当前已开启的玩法
    if matches!(t, "功能" | "玩法" | "内置玩法" | "暖群玩法") {
        return hit("menu", "功能菜单", FeatureRequest::Menu);
    }

    if store.is_on("weather") {
        if let Some(city) = parse_weather(t) {
            return hit("weather", "天气查询", FeatureRequest::Weather(city));
        }
    }
    if store.is_on("checkin") {
        if ["签到", "打卡", "我要签到", "今日签到"].contains(&t) {
            return hit("checkin", "每日签到", FeatureRequest::Checkin);
        }
        if ["签到排行", "签到排行榜", "签到榜", "打卡排行", "打卡排行榜"].contains(&t) {
            return hit("checkin", "签到排行", FeatureRequest::CheckinRank);
        }
    }
    if store.is_on("fortune") && ["运势", "今日运势", "今天运势", "抽签", "求签", "今日签"].contains(&t) {
        return hit("fortune", "今日运势", FeatureRequest::Fortune);
    }
    if store.is_on("compliment") && ["夸我", "夸夸我", "夸夸", "彩虹屁", "夸一下我"].contains(&t) {
        return hit("compliment", "夸夸", FeatureRequest::Compliment);
    }
    if store.is_on("answer") {
        if let Some(q) = parse_answer(t) {
            return hit("answer", "答案之书", FeatureRequest::Answer(q));
        }
    }
    if store.is_on("choose") {
        if let Some(opts) = parse_choose(t) {
            return hit("choose", "帮我选", FeatureRequest::Choose(opts));
        }
        if matches!(
            t,
            "吃什么" | "吃啥" | "吃什么好" | "今天吃什么" | "今天吃啥" | "中午吃什么" | "午饭吃什么" | "晚上吃什么" | "晚饭吃什么" | "夜宵吃什么"
        ) {
            return hit("choose", "今天吃啥", FeatureRequest::Eat);
        }
    }
    if store.is_on("joke") && ["冷笑话", "讲个笑话", "笑话", "来个冷笑话", "来个笑话"].contains(&t) {
        return hit("joke", "冷笑话", FeatureRequest::Joke);
    }
    if store.is_on("hitokoto") && ["一言", "金句", "来句金句", "随机一言", "语录", "来句语录"].contains(&t) {
        return hit("hitokoto", "一言金句", FeatureRequest::Hitokoto);
    }
    if store.is_on("cat") && ["猫猫", "来只猫", "吸猫", "猫猫图", "随机猫猫", "来张猫猫图"].contains(&t) {
        return hit("cat", "随机猫猫图", FeatureRequest::Cat);
    }
    if store.is_on("dog") && ["狗狗", "来只狗", "撸狗", "狗狗图", "随机狗狗", "来张狗狗图"].contains(&t) {
        return hit("dog", "随机狗狗图", FeatureRequest::Dog);
    }
    None
}

fn clean_city(raw: &str) -> String {
    let mut s = raw.trim();
    for p in ["在", "去"] {
        if let Some(r) = s.strip_prefix(p) {
            s = r.trim();
        }
    }
    for suf in ["的", "市"] {
        if let Some(r) = s.strip_suffix(suf) {
            if r.chars().count() >= 2 {
                s = r.trim();
            }
        }
    }
    s.chars().take(16).collect()
}

/// 从消息里解析天气查询的城市（空串表示按 IP 定位）。
pub fn parse_weather(text: &str) -> Option<String> {
    let t = text
        .trim()
        .trim_end_matches(|c: char| matches!(c, '?' | '？' | '。' | '!' | '！' | '~' | '～'))
        .trim();
    if t.is_empty() || !t.contains("天气") {
        return None;
    }
    const NO_CITY: &[&str] = &[
        "天气",
        "天气预报",
        "天气情况",
        "天气怎么样",
        "天气如何",
        "天气查询",
        "查天气",
        "查询天气",
        "查一下天气",
        "今天天气",
        "今天天气怎么样",
        "今天天气如何",
        "现在天气",
        "现在天气怎么样",
    ];
    if NO_CITY.contains(&t) {
        return Some(String::new());
    }

    // 「天气 北京」「天气：北京」「查天气 北京」「天气北京」
    for p in ["天气查询", "天气预报", "查天气", "天气"] {
        if let Some(rest) = t.strip_prefix(p) {
            if rest.len() < t.len() {
                let r = rest
                    .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '：' | ':' | '，' | ',' | '-' | '—'))
                    .trim();
                if !r.is_empty()
                    && r.chars().count() <= 16
                    && !r.contains("怎么样")
                    && !r.contains("如何")
                    && !r.contains("吗")
                    && !r.contains("天气")
                {
                    return Some(clean_city(r));
                }
            }
        }
    }

    // 「北京天气」「北京的天气」「北京天气预报」
    for suffix in ["天气预报", "的天气", "天气"] {
        if let Some(prefix) = t.strip_suffix(suffix) {
            let city = prefix.trim().trim_end_matches(|c: char| matches!(c, '的' | ' '));
            if !city.is_empty() && city.chars().count() <= 12 && !city.contains("天气") {
                if matches!(city, "今天" | "明天" | "现在" | "这里" | "这边") {
                    return Some(String::new());
                }
                return Some(clean_city(city));
            }
        }
    }
    None
}

fn parse_answer(text: &str) -> Option<String> {
    let t = text.trim();
    if t == "答案" {
        return Some(String::new());
    }
    for p in ["翻开答案之书", "答案之书"] {
        if let Some(rest) = t.strip_prefix(p) {
            let q = rest
                .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '：' | ':' | '，' | ','))
                .trim();
            return Some(q.chars().take(60).collect());
        }
    }
    None
}

pub fn split_options(rest: &str) -> Vec<String> {
    let normalized = rest
        .replace("还是", " ")
        .replace("或者", " ")
        .replace("VS", " ")
        .replace("vs", " ");
    normalized
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | '、' | '/' | '|' | '｜'))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_choose(text: &str) -> Option<Vec<String>> {
    let t = text
        .trim()
        .trim_end_matches(|c: char| matches!(c, '?' | '？' | '。' | '!' | '！'));
    for p in [
        "帮我选一下",
        "帮我选择",
        "帮我选",
        "帮我挑",
        "帮我决定",
        "选一个",
        "二选一",
        "给个建议",
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '：' | ':' | '，' | ','));
            return Some(split_options(rest));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 执行（联网 / 本地玩法）
// ---------------------------------------------------------------------------

pub enum FeatureAction {
    Text(String),
    Image(String),
}

pub struct FeatureReply {
    pub id: &'static str,
    pub title: &'static str,
    pub action: FeatureAction,
}

pub async fn execute(
    app: &AppHandle,
    daemon: &Daemon,
    account: &str,
    thread: &str,
    sender: &str,
    hit: FeatureHit,
) -> FeatureReply {
    let FeatureHit { id, title, request } = hit;
    let action = match request {
        FeatureRequest::Menu => {
            let store = {
                let state = app.state::<AppState>();
                let s = state.features.lock().unwrap();
                s.clone()
            };
            FeatureAction::Text(menu_text(&store))
        }
        FeatureRequest::Weather(city) => run_weather(&daemon.http, &city).await,
        FeatureRequest::Hitokoto => run_hitokoto(&daemon.http).await,
        FeatureRequest::Cat => run_cat(&daemon.http).await,
        FeatureRequest::Dog => run_dog(&daemon.http).await,
        FeatureRequest::Checkin => run_checkin(app, daemon, account, thread, sender).await,
        FeatureRequest::CheckinRank => run_checkin_rank(app, thread, sender).await,
        FeatureRequest::Fortune => run_fortune(app, daemon, account, sender).await,
        FeatureRequest::Compliment => run_compliment(app, daemon, account, sender).await,
        FeatureRequest::Answer(q) => run_answer(q),
        FeatureRequest::Choose(opts) => run_choose(opts),
        FeatureRequest::Eat => run_eat(),
        FeatureRequest::Joke => run_joke(),
    };
    FeatureReply { id, title, action }
}

fn menu_text(store: &FeatureStore) -> String {
    let on: Vec<&Meta> = CATALOG.iter().filter(|m| store.is_on(m.id)).collect();
    if on.is_empty() {
        return "🎮 内置玩法\n目前还没有开启任何玩法：打开 wxbot 面板左侧「内置玩法」，把想要的开关打开即可。".to_string();
    }
    let mut s = String::from("🎮 内置玩法（当前已开启）\n");
    for m in &on {
        s.push_str(&format!("{} {}：{}\n", m.emoji, m.name, m.keywords.join(" / ")));
    }
    s.push_str("想看更多就发「帮助」，开关在面板左侧「内置玩法」里。");
    s
}

// ----------------------------- 天气 -----------------------------

fn weather_emoji(code: i64) -> &'static str {
    match code {
        0 => "☀️",
        1 => "🌤️",
        2 => "⛅",
        3 => "☁️",
        45 | 48 => "🌫️",
        51 | 53 | 55 | 56 | 57 => "🌦️",
        61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 => "🌧️",
        71 | 73 | 75 | 77 | 85 | 86 => "❄️",
        95 | 96 | 99 => "⛈️",
        _ => "🌤️",
    }
}

fn weather_desc(code: i64) -> &'static str {
    match code {
        0 => "晴",
        1 => "少云",
        2 => "多云",
        3 => "阴",
        45 | 48 => "有雾",
        51 | 53 | 55 => "毛毛雨",
        56 | 57 => "冻毛毛雨",
        61 => "小雨",
        63 => "中雨",
        65 => "大雨",
        66 | 67 => "冻雨",
        71 => "小雪",
        73 => "中雪",
        75 => "大雪",
        77 => "雪粒",
        80 | 81 | 82 => "阵雨",
        85 | 86 => "阵雪",
        95 => "雷阵雨",
        96 | 99 => "雷暴伴冰雹",
        _ => "多云",
    }
}

fn clothing_advice(tmin: f64) -> &'static str {
    if tmin <= 0.0 {
        "🧥 穿衣：气温很低，羽绒服 / 厚棉服安排上，注意保暖！"
    } else if tmin <= 10.0 {
        "🧥 穿衣：偏冷，外套加毛衣，别冻着～"
    } else if tmin <= 18.0 {
        "👕 穿衣：微凉，长袖 + 薄外套刚刚好"
    } else if tmin <= 26.0 {
        "👕 穿衣：舒适，长袖短袖都行"
    } else {
        "🩳 穿衣：偏热，短袖短裤，记得多喝水"
    }
}

fn fnum(v: &Value, ptr: &str, default: f64) -> f64 {
    v.pointer(ptr).and_then(|x| x.as_f64()).unwrap_or(default)
}

async fn fetch_json(http: &reqwest::Client, url: &str) -> Result<Value, String> {
    let resp = http
        .get(url)
        .timeout(Duration::from_secs(10))
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) wxbot/0.8")
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "请求超时".to_string()
            } else {
                format!("网络请求失败：{e}")
            }
        })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("接口返回 HTTP {}", status.as_u16()));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| format!("解析接口返回失败：{e}"))
}

/// Photon（OpenStreetMap）里可当作「城市」的 place 类型及优先级（数字越小越优先）。
fn photon_place_rank(value: &str) -> Option<u8> {
    Some(match value {
        "city" | "municipality" => 0,
        "province" | "state" => 1,
        "region" | "county" | "district" => 2,
        "town" | "borough" => 3,
        "village" => 4,
        "hamlet" | "locality" => 5,
        _ => return None,
    })
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

fn city_name_matches(query: &str, name: &str) -> bool {
    let q = query.trim().trim_end_matches(|c| matches!(c, '市' | '县' | '区' | '省'));
    let n = name.trim().trim_end_matches(|c| matches!(c, '市' | '县' | '区' | '省'));
    !q.is_empty() && !n.is_empty() && (n == q || n.contains(q) || q.contains(n))
}

/// 从 Photon（OpenStreetMap）的返回里挑出最合适的城市 / 行政区。
/// Open-Meteo 的城市库来自 GeoNames，国内县级市和部分地级市（如 晋江、泉州）查不到，
/// 所以查不到时用这份数据兜底。返回 (名称, 所属省市, 纬度, 经度)。
pub fn parse_photon_place(v: &Value, query: &str) -> Option<(String, String, f64, f64)> {
    let feats = v.get("features")?.as_array()?;
    // 中文查询必须能对上名字，避免把河名 / 同名村子当成城市；英文等外文查询直接取排名最高的行政区
    let require_match = has_cjk(query);
    let mut best: Option<(u8, usize, String, String, f64, f64)> = None;
    for (idx, f) in feats.iter().enumerate() {
        let p = f.get("properties")?;
        if p.get("osm_key").and_then(|x| x.as_str()) != Some("place") {
            continue;
        }
        let Some(rank) = p
            .get("osm_value")
            .and_then(|x| x.as_str())
            .and_then(photon_place_rank)
        else {
            continue;
        };
        let Some(name) = p
            .get("name")
            .and_then(|x| x.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if require_match && !city_name_matches(query, name) {
            continue;
        }
        let coords = f.pointer("/geometry/coordinates").and_then(|c| c.as_array());
        let (Some(lon), Some(lat)) = (
            coords.and_then(|c| c.first()).and_then(|x| x.as_f64()),
            coords.and_then(|c| c.get(1)).and_then(|x| x.as_f64()),
        ) else {
            continue;
        };
        let mut region_parts: Vec<String> = Vec::new();
        for key in ["state", "county"] {
            if let Some(r) = p.get(key).and_then(|x| x.as_str()) {
                let r = r.trim();
                if !r.is_empty() && r != name && !region_parts.iter().any(|x| x == r) {
                    region_parts.push(r.to_string());
                }
            }
        }
        if let Some(country) = p.get("country").and_then(|x| x.as_str()) {
            let country = country.trim();
            if !country.is_empty()
                && country != "中国"
                && country != "China"
                && !region_parts.iter().any(|x| x == country)
            {
                region_parts.push(country.to_string());
            }
        }
        let better = match &best {
            None => true,
            Some((br, bi, ..)) => (rank, idx) < (*br, *bi),
        };
        if better {
            best = Some((
                rank,
                idx,
                name.to_string(),
                region_parts.join(" "),
                lat,
                lon,
            ));
        }
    }
    best.map(|(_, _, name, region, lat, lon)| (name, region, lat, lon))
}

async fn photon_lookup(
    http: &reqwest::Client,
    city: &str,
) -> Result<Option<(String, String, f64, f64)>, String> {
    let url = format!(
        "https://photon.komoot.io/api/?q={}&limit=10",
        enc(city)
    );
    let v = fetch_json(http, &url).await?;
    Ok(parse_photon_place(&v, city))
}

async fn locate_city(
    http: &reqwest::Client,
    city: &str,
) -> Result<(String, String, f64, f64), String> {
    let city = city.trim();
    if city.is_empty() {
        let v = fetch_json(http, "https://ipwho.is/?lang=zh-CN")
            .await
            .map_err(|e| format!("没带城市名，IP 定位也失败了（{e}）；试试发送：天气 北京"))?;
        if v.get("success").and_then(|x| x.as_bool()) == Some(false) {
            return Err("没带城市名，也定位不到当前城市；试试发送：天气 北京".to_string());
        }
        let (Some(lat), Some(lon)) = (
            v.get("latitude").and_then(|x| x.as_f64()),
            v.get("longitude").and_then(|x| x.as_f64()),
        ) else {
            return Err("IP 定位失败；试试发送：天气 北京".to_string());
        };
        let place = v
            .get("city")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "当前位置".to_string());
        let region = [v.get("region"), v.get("country")]
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && *s != place.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        return Ok((place, region, lat, lon));
    }
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=zh&format=json",
        enc(city)
    );
    let primary = fetch_json(http, &url).await;
    if let Ok(v) = &primary {
        if let Some(first) = v
            .get("results")
            .and_then(|x| x.as_array())
            .and_then(|a| a.first())
        {
            let (Some(lat), Some(lon)) = (
                first.get("latitude").and_then(|x| x.as_f64()),
                first.get("longitude").and_then(|x| x.as_f64()),
            ) else {
                return Err("城市坐标解析失败，稍后再试试".to_string());
            };
            let name = first
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or(city)
                .to_string();
            let region = [first.get("admin1"), first.get("country")]
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && *s != name.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            return Ok((name, region, lat, lon));
        }
    }
    // Open-Meteo 查不到（国内县级市 / 部分地级市常见，如晋江、泉州）→ 用 OpenStreetMap 的 Photon 兜底
    match photon_lookup(http, city).await {
        Ok(Some(found)) => return Ok(found),
        Ok(None) => {}
        Err(e) => {
            if let Err(oe) = primary {
                return Err(format!("查询城市失败：{oe}（备用城市库：{e}）"));
            }
        }
    }
    Err(format!("没找到城市「{city}」，换个写法试试，比如：天气 北京"))
}

async fn run_weather(http: &reqwest::Client, city: &str) -> FeatureAction {
    let (place, region, lat, lon) = match locate_city(http, city).await {
        Ok(v) => v,
        Err(e) => return FeatureAction::Text(e),
    };
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m&daily=temperature_2m_max,temperature_2m_min,precipitation_probability_max,weather_code&timezone=auto&forecast_days=1"
    );
    let v = match fetch_json(http, &url).await {
        Ok(v) => v,
        Err(e) => return FeatureAction::Text(format!("天气接口暂时不可用（{e}），稍后再试试～")),
    };
    let temp = fnum(&v, "/current/temperature_2m", 0.0);
    let feels = fnum(&v, "/current/apparent_temperature", temp);
    let hum = fnum(&v, "/current/relative_humidity_2m", 0.0);
    let wind = fnum(&v, "/current/wind_speed_10m", 0.0);
    let code = v
        .pointer("/current/weather_code")
        .and_then(|x| x.as_i64())
        .unwrap_or(0);
    let tmax = fnum(&v, "/daily/temperature_2m_max/0", temp);
    let tmin = fnum(&v, "/daily/temperature_2m_min/0", temp);
    let pop = fnum(&v, "/daily/precipitation_probability_max/0", 0.0);
    let day_code = v
        .pointer("/daily/weather_code/0")
        .and_then(|x| x.as_i64())
        .unwrap_or(code);
    let date = v
        .pointer("/daily/time/0")
        .and_then(|x| x.as_str())
        .and_then(|s| s.get(s.len().saturating_sub(5)..))
        .unwrap_or("");
    let emoji = weather_emoji(day_code);
    let desc = weather_desc(day_code);
    let rain = if pop >= 50.0 {
        format!(" · 降水概率 {pop:.0}%（记得带伞☔）")
    } else {
        format!(" · 降水概率 {pop:.0}%")
    };
    let mut head = format!("{emoji} {place} 今日天气");
    if !region.is_empty() {
        head.push_str(&format!("（{region}）"));
    }
    if !date.is_empty() {
        head.push_str(&format!(" {date}"));
    }
    let body = format!(
        "{head}\n当前：{desc} {temp:.1}℃（体感 {feels:.1}℃）\n湿度 {hum:.0}% · 风速 {wind:.1} km/h\n今日：{tmin:.1}℃ ~ {tmax:.1}℃{rain}\n{}",
        clothing_advice(tmin)
    );
    FeatureAction::Text(body)
}

// ----------------------------- 联网小功能 -----------------------------

async fn run_hitokoto(http: &reqwest::Client) -> FeatureAction {
    let v = match fetch_json(http, "https://v1.hitokoto.cn/?encode=json&charset=utf-8").await {
        Ok(v) => v,
        Err(e) => return FeatureAction::Text(format!("一言接口开小差了（{e}），稍后再试试～")),
    };
    let text = v
        .get("hitokoto")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim();
    if text.is_empty() {
        return FeatureAction::Text("一言接口返回了空内容，稍后再试试～".to_string());
    }
    let from = v.get("from").and_then(|x| x.as_str()).unwrap_or("").trim();
    let who = v.get("from_who").and_then(|x| x.as_str()).unwrap_or("").trim();
    let mut s = format!("💬 「{text}」");
    if !who.is_empty() && !from.is_empty() {
        s.push_str(&format!("\n—— {who}《{from}》"));
    } else if !from.is_empty() {
        s.push_str(&format!("\n—— {from}"));
    } else if !who.is_empty() {
        s.push_str(&format!("\n—— {who}"));
    }
    FeatureAction::Text(s)
}

async fn run_cat(http: &reqwest::Client) -> FeatureAction {
    let v = match fetch_json(http, "https://api.thecatapi.com/v1/images/search?limit=1").await {
        Ok(v) => v,
        Err(e) => return FeatureAction::Text(format!("猫猫图接口开小差了（{e}），稍后再试试～")),
    };
    let url = v
        .as_array()
        .and_then(|a| a.first())
        .and_then(|o| o.get("url"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if url.is_empty() || !url.starts_with("http") {
        return FeatureAction::Text("没拿到猫猫图，稍后再试试～".to_string());
    }
    FeatureAction::Image(url.replace(' ', "%20"))
}

async fn run_dog(http: &reqwest::Client) -> FeatureAction {
    let v = match fetch_json(http, "https://dog.ceo/api/breeds/image/random").await {
        Ok(v) => v,
        Err(e) => return FeatureAction::Text(format!("狗狗图接口开小差了（{e}），稍后再试试～")),
    };
    let url = v
        .get("message")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if url.is_empty() || !url.starts_with("http") || v.get("status").and_then(|x| x.as_str()) != Some("success") {
        return FeatureAction::Text("没拿到狗狗图，稍后再试试～".to_string());
    }
    FeatureAction::Image(url.replace(' ', "%20"))
}

// ----------------------------- 群友昵称 -----------------------------

fn short_name(sender: &str) -> String {
    let tail: String = sender
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if tail.is_empty() {
        "群友".to_string()
    } else {
        format!("群友{tail}")
    }
}

async fn sender_name(app: &AppHandle, daemon: &Daemon, account: &str, sender: &str) -> String {
    if sender.is_empty() {
        return "群友".to_string();
    }
    let cached = {
        let state = app.state::<AppState>();
        let names = state.names.lock().unwrap();
        names.get(sender).cloned()
    };
    if let Some(n) = cached {
        if !n.is_empty() {
            return n;
        }
    }
    let mut name = String::new();
    if let Ok(v) = daemon
        .get_json(&format!(
            "/v1/accounts/{}/contacts/{}",
            enc(account),
            enc(sender)
        ))
        .await
    {
        name = ["displayName", "remark", "nickname", "username"]
            .iter()
            .find_map(|k| {
                v.get(*k)
                    .and_then(|x| x.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_default();
    }
    if name.is_empty() {
        return short_name(sender);
    }
    {
        let state = app.state::<AppState>();
        let mut cache = state.names.lock().unwrap();
        if cache.len() > 2000 {
            cache.clear();
        }
        cache.insert(sender.to_string(), name.clone());
    }
    name
}

// ----------------------------- 本地暖群玩法 -----------------------------

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// 公历日期（days 为 1970-01-01 起的天数）。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 北京时间（UTC+8）的天数和 MM-DD 日期字符串。
fn beijing_day_date(secs: u64) -> (u32, String) {
    let local = secs + 8 * 3600;
    let day = (local / 86400) as i64;
    let (_y, m, d) = civil_from_days(day);
    (day.max(0) as u32, format!("{m:02}-{d:02}"))
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn rand_index(len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let t = now_nanos();
    ((t ^ (t >> 17)) as usize) % len
}

// 签到 --------------------------------------------------------------

/// 执行一次签到（纯逻辑，方便单测）。返回 (回复文案, 数据是否变化)。
pub fn apply_checkin(
    store: &mut CheckinStore,
    thread: &str,
    sender: &str,
    name: &str,
    today: u32,
    date: &str,
) -> (String, bool) {
    let group = store.groups.entry(thread.to_string()).or_default();
    let order = group.values().filter(|u| u.last_day == today).count() + 1;
    let user = group.entry(sender.to_string()).or_default();
    if !name.is_empty() {
        user.name = name.to_string();
    }
    if user.last_day == today {
        return (
            format!(
                "📅 {name} 今天已经签过到啦～\n已连续 {} 天 · 累计 {} 天，明天再来！",
                user.streak.max(1),
                user.total
            ),
            false,
        );
    }
    if user.last_day != 0 && user.last_day + 1 == today {
        user.streak += 1;
    } else {
        user.streak = 1;
    }
    user.last_day = today;
    user.total += 1;
    let streak = user.streak;
    let total = user.total;
    (
        format!(
            "✅ 签到成功！（{date}）\n{name} 已连续签到 {streak} 天 · 累计 {total} 天\n今天第 {order} 位签到，明天也要来哦～"
        ),
        true,
    )
}

async fn run_checkin(
    app: &AppHandle,
    daemon: &Daemon,
    account: &str,
    thread: &str,
    sender: &str,
) -> FeatureAction {
    let name = sender_name(app, daemon, account, sender).await;
    let (today, date) = beijing_day_date(now_unix());
    let state = app.state::<AppState>();
    let mut next = {
        let store = state.checkins.lock().unwrap();
        store.clone()
    };
    let (msg, changed) = apply_checkin(&mut next, thread, sender, &name, today, &date);
    if changed {
        if let Err(e) = save_checkins(&state.checkins_path, &next) {
            return FeatureAction::Text(format!("签到失败：{e}"));
        }
        *state.checkins.lock().unwrap() = next;
    }
    FeatureAction::Text(msg)
}

async fn run_checkin_rank(app: &AppHandle, thread: &str, sender: &str) -> FeatureAction {
    let (today, _date) = beijing_day_date(now_unix());
    let next = {
        let state = app.state::<AppState>();
        let store = state.checkins.lock().unwrap();
        store.clone()
    };
    let Some(group) = next.groups.get(thread) else {
        return FeatureAction::Text("📊 这个群还没有人签到，发送「签到」抢占第一名吧！".to_string());
    };
    if group.is_empty() {
        return FeatureAction::Text("📊 这个群还没有人签到，发送「签到」抢占第一名吧！".to_string());
    }
    let mut users: Vec<(String, CheckinUser)> =
        group.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    users.sort_by(|a, b| {
        b.1.total
            .cmp(&a.1.total)
            .then_with(|| b.1.streak.cmp(&a.1.streak))
    });
    let mut lines = vec![format!("📊 本群签到排行榜（{}）", beijing_day_date(now_unix()).1)];
    for (i, (id, u)) in users.iter().take(5).enumerate() {
        let who = if u.name.trim().is_empty() {
            short_name(id)
        } else {
            u.name.clone()
        };
        let today_mark = if u.last_day == today { " ✅" } else { "" };
        lines.push(format!(
            "{}. {} · 连续 {} 天 · 累计 {} 天{}",
            i + 1,
            who,
            u.streak,
            u.total,
            today_mark
        ));
    }
    if let Some((pos, _)) = users.iter().enumerate().find(|(_, (id, _))| id == sender) {
        if pos >= 5 {
            lines.push(format!("你目前排在第 {} 名，继续加油～", pos + 1));
        }
    }
    FeatureAction::Text(lines.join("\n"))
}

// 运势 --------------------------------------------------------------

const FORTUNE_LEVELS: &[(&str, &str)] = &[
    ("🌟", "大吉"),
    ("✨", "中吉"),
    ("🍀", "小吉"),
    ("🙂", "吉"),
    ("🌤️", "末吉"),
];
const LUCKY_COLORS: &[&str] = &[
    "薄荷绿", "奶油白", "樱花粉", "天空蓝", "鹅黄", "丁香紫", "珊瑚橘", "抹茶绿", "雾霾蓝", "焦糖棕",
];
const LUCKY_THINGS: &[&str] = &[
    "喝奶茶", "早睡", "发红包", "吃火锅", "散步", "听歌", "整理房间", "联系老朋友", "运动半小时",
    "夸夸别人", "看一部电影", "晒太阳", "吃水果", "写点东西", "拍张照片",
];
const BAD_THINGS: &[&str] = &[
    "熬夜", "冲动消费", "久坐不动", "拖延", "生气", "空腹喝咖啡", "刷手机到凌晨", "跟人抬杠", "忘了喝水", "忘记带伞",
];
const FORTUNE_TIPS: &[&str] = &[
    "慢慢来，比较快。",
    "今天适合主动一点，好运在等你。",
    "保持好心情，好事会发生。",
    "别想太多，先迈出第一步。",
    "多喝热水，少点内耗。",
    "有惊喜在拐角处，记得抬头看看。",
    "今天的你，比昨天更厉害一点。",
    "稳住，你能行。",
    "把开心分给别人，会变成双倍开心。",
    "小确幸正在派送中，请注意查收。",
];

fn pick<'a>(list: &'a [&'a str], seed: u64, salt: u64) -> &'a str {
    if list.is_empty() {
        return "";
    }
    let h = seed ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    list[(h as usize) % list.len()]
}

async fn run_fortune(app: &AppHandle, daemon: &Daemon, account: &str, sender: &str) -> FeatureAction {
    let name = sender_name(app, daemon, account, sender).await;
    let (today, date) = beijing_day_date(now_unix());
    let seed = fnv1a(&format!("{today}-{sender}"));
    let (emoji, level) = {
        let idx = (seed as usize) % FORTUNE_LEVELS.len();
        FORTUNE_LEVELS[idx]
    };
    let color = pick(LUCKY_COLORS, seed, 1);
    let number = (seed >> 8) % 9 + 1;
    let good1 = pick(LUCKY_THINGS, seed, 2);
    let mut good2 = pick(LUCKY_THINGS, seed, 3);
    if good2 == good1 {
        let idx = ((seed >> 12) as usize + 1) % LUCKY_THINGS.len();
        good2 = LUCKY_THINGS[idx];
    }
    let bad = pick(BAD_THINGS, seed, 4);
    let tip = pick(FORTUNE_TIPS, seed, 5);
    let text = format!(
        "🔮 {name} 的今日运势（{date}）\n运势：{emoji} {level}\n幸运色：{color} · 幸运数字：{number}\n宜：{good1}、{good2}\n忌：{bad}\n一句话：{tip}"
    );
    FeatureAction::Text(text)
}

// 夸夸 --------------------------------------------------------------

const COMPLIMENTS: &[&str] = &[
    "{} 你今天也在闪闪发光呢，谁跟你聊天谁开心～",
    "{} 的气质就像刚出炉的舒芙蕾，又软又甜！",
    "{} 一开口，群里的空气都变甜了。",
    "{} 的靠谱程度，值得发一朵小红花 🌸",
    "{} 今天也很棒，记得好好夸夸自己。",
    "{} 出马，一个顶俩！",
    "{} 的幽默感，是群里的快乐源泉。",
    "{} 笑起来一定很好看，多笑笑呀～",
    "{} 做事认真又细心，谁不喜欢呢？",
    "{} 就像小太阳，走到哪里哪里亮 ☀️",
    "{} 的好运正在路上，请保持好心情！",
    "{} 是那种让人一聊天就放松下来的宝藏群友。",
    "{} 今天也辛苦了，你做的每件事都很有意义。",
    "{} 的想法总是让人眼前一亮 ✨",
    "{} 的温柔和耐心，是群里最珍贵的存在。",
    "{} 值得一杯热奶茶和一个大大的拥抱 🧋",
    "{} 越来越厉害了，未来可期！",
    "{} 随便一站就是群里的门面担当。",
    "{} 的每句话都很有分量，大家都爱听。",
    "{} 今天也元气满满，继续保持呀！",
    "{} 是个宝藏，越了解越喜欢。",
    "{} 的坚持大家都看在眼里，真的超棒。",
    "{} 一笑，烦恼都跑光光啦～",
    "{} 就是传说中的锦鲤本鲤，快蹭蹭好运 🍀",
];

async fn run_compliment(app: &AppHandle, daemon: &Daemon, account: &str, sender: &str) -> FeatureAction {
    let name = sender_name(app, daemon, account, sender).await;
    let tpl = COMPLIMENTS[rand_index(COMPLIMENTS.len())];
    FeatureAction::Text(format!("🌈 {}", tpl.replace("{}", &name)))
}

// 答案之书 ----------------------------------------------------------

const ANSWERS: &[&str] = &[
    "好的，就这么办。",
    "再等等，时机还没到。",
    "别犹豫，冲！",
    "答案其实就在你心里。",
    "换个角度想想。",
    "一定可以的。",
    "问问身边的朋友吧。",
    "不如先睡一觉再说。",
    "放手去做，别怕。",
    "顺其自然就好。",
    "值得一试。",
    "再考虑一下吧。",
    "是的，你猜对了。",
    "不太建议。",
    "现在还不是时候。",
    "会有意想不到的转机。",
    "先把眼前的小事做好。",
    "相信你的第一直觉。",
    "答案是否定的。",
    "大胆一点，没问题的。",
    "慢一点也没关系。",
    "这件事值得认真对待。",
    "先去喝杯水冷静一下。",
    "会有贵人帮你的。",
    "别把简单的事想复杂了。",
    "今天不宜做这个决定。",
    "明天再问一次试试？",
    "答案在风中，也在你脚下。",
];

fn run_answer(q: String) -> FeatureAction {
    let a = ANSWERS[rand_index(ANSWERS.len())];
    if q.trim().is_empty() {
        FeatureAction::Text(format!("📖 答案之书\n答案：{a}"))
    } else {
        FeatureAction::Text(format!("📖 答案之书\n问：{}\n答：{a}", q.trim()))
    }
}

// 帮我选 / 吃什么 -----------------------------------------------------

const DISHES: &[&str] = &[
    "麻辣烫", "火锅", "烧烤", "兰州拉面", "黄焖鸡米饭", "沙县小吃", "煲仔饭", "盖浇饭", "麻辣香锅",
    "酸菜鱼", "米线", "螺蛳粉", "炸鸡汉堡", "披萨", "寿司", "烤肉拌饭", "饺子", "小笼包", "煎饼果子",
    "手抓饼", "轻食沙拉", "日式拉面", "咖喱饭", "铁板饭", "冒菜", "串串香", "烤鱼", "炒饭", "肠粉",
    "肉夹馍", "汉堡薯条", "石锅拌饭",
];

fn run_choose(opts: Vec<String>) -> FeatureAction {
    if opts.len() < 2 {
        return FeatureAction::Text(
            "🎲 用法：帮我选 选项A 选项B（也可以用逗号、顿号、或者「还是」隔开）\n例如：帮我选 火锅 烧烤 麻辣烫".to_string(),
        );
    }
    let idx = rand_index(opts.len());
    FeatureAction::Text(format!(
        "🎲 帮你选好了：{}\n（候选：{}）",
        opts[idx],
        opts.join(" / ")
    ))
}

fn run_eat() -> FeatureAction {
    let dish = DISHES[rand_index(DISHES.len())];
    FeatureAction::Text(format!("🍜 今天吃：{dish}！\n（不满意就再发一次「吃什么」）"))
}

// 冷笑话 ------------------------------------------------------------

const JOKES: &[&str] = &[
    "为什么数学书总是很忧伤？因为它有太多的问题。",
    "企鹅为什么不怕冷？因为它穿着燕尾服。",
    "小明的数学考了 0 分，他说：没关系，下次我从零开始。",
    "老板问我：你对加班有什么看法？我说：我坐着看。",
    "为什么鱼不能上树？因为会掉下来。",
    "0 对 8 说：胖就胖呗，还系什么腰带。",
    "我问冰箱：你冷不冷？冰箱说：不冷，我全年无休。",
    "包子去理发，理发师问：要什么发型？包子说：剃个头吧。",
    "为什么程序员喜欢把电脑放进冰箱？因为他们想要低温运行。",
    "两个番茄走在路上，一个被踩扁了，另一个说：番茄酱！",
    "为什么蘑菇总是很受欢迎？因为它是菇（Good）的。",
    "有人问我：你长得像不像明星？我说：像，像星期六。",
    "书上说早睡早起身体好，于是我决定：只看书，不照做。",
    "蚊子为什么总在耳边嗡嗡？因为它也在等外卖。",
    "我问 GPS：人生的路怎么走？GPS 说：正在为您重新规划路线。",
];

fn run_joke() -> FeatureAction {
    let j = JOKES[rand_index(JOKES.len())];
    FeatureAction::Text(format!("🧊 {j}\n—— 笑一个吧，群友～"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalog_ids_are_unique_and_valid() {
        let mut seen = std::collections::HashSet::new();
        for m in CATALOG {
            assert!(seen.insert(m.id), "功能 id 重复：{}", m.id);
            assert!(!m.name.is_empty());
            assert!(!m.keywords.is_empty());
        }
        let mut store = FeatureStore::default();
        assert!(catalog(&store).iter().all(|f| !f.enabled));
        set_feature(&mut store, "weather", true).unwrap();
        assert!(store.is_on("weather"));
        assert!(!store.is_on("cat"));
        assert!(set_feature(&mut store, "nope", true).is_err());
        set_all(&mut store, true);
        assert!(catalog(&store).iter().all(|f| f.enabled));
    }

    #[test]
    fn weather_parsing() {
        assert_eq!(parse_weather("天气"), Some(String::new()));
        assert_eq!(parse_weather("今天天气怎么样？"), Some(String::new()));
        assert_eq!(parse_weather("天气 北京"), Some("北京".to_string()));
        assert_eq!(parse_weather("天气：上海"), Some("上海".to_string()));
        assert_eq!(parse_weather("查天气 广州"), Some("广州".to_string()));
        assert_eq!(parse_weather("深圳天气"), Some("深圳".to_string()));
        assert_eq!(parse_weather("杭州的天气"), Some("杭州".to_string()));
        assert_eq!(parse_weather("成都天气预报"), Some("成都".to_string()));
        // 不带「天气」两个字、或者是在闲聊，不触发
        assert_eq!(parse_weather("北京"), None);
        assert_eq!(parse_weather("今天天气真不错"), None);
        // 县级市：「晋江天气」要能解析出城市「晋江」
        assert_eq!(parse_weather("晋江天气"), Some("晋江".to_string()));
        assert_eq!(parse_weather("天气 晋江市"), Some("晋江".to_string()));
    }

    #[test]
    fn photon_place_parsing_picks_city_over_river_or_town() {
        // 模拟 Photon 对「晋江」的返回：第一条是河，后面才有「晋江市」这个 city
        let jinjiang = json!({
            "features": [
                {"properties": {"osm_key": "waterway", "osm_value": "river", "name": "晋江", "state": "福建省", "country": "中国"},
                 "geometry": {"type": "Point", "coordinates": [118.531, 24.942]}},
                {"properties": {"osm_key": "railway", "osm_value": "station", "name": "晋江", "city": "晋江市", "county": "泉州市", "state": "福建省", "country": "中国"},
                 "geometry": {"type": "Point", "coordinates": [118.454, 24.798]}},
                {"properties": {"osm_key": "place", "osm_value": "city", "name": "晋江市", "county": "泉州市", "state": "福建省", "country": "中国"},
                 "geometry": {"type": "Point", "coordinates": [118.548, 24.784]}}
            ]
        });
        let got = parse_photon_place(&jinjiang, "晋江").expect("should find 晋江市");
        assert_eq!(got.0, "晋江市");
        assert_eq!(got.1, "福建省 泉州市");
        assert!((got.2 - 24.784).abs() < 1e-6);
        assert!((got.3 - 118.548).abs() < 1e-6);

        // 只有同名河流时，不能把河当成城市
        let river_only = json!({
            "features": [
                {"properties": {"osm_key": "waterway", "osm_value": "river", "name": "晋江", "country": "中国"},
                 "geometry": {"type": "Point", "coordinates": [118.531, 24.942]}}
            ]
        });
        assert!(parse_photon_place(&river_only, "晋江").is_none());

        // 昆山：同名村子 / 镇排在前面，也应该选到「昆山市」（place city）
        let kunshan = json!({
            "features": [
                {"properties": {"osm_key": "place", "osm_value": "village", "name": "昆山", "state": "四川省", "country": "中国"},
                 "geometry": {"type": "Point", "coordinates": [103.847, 30.541]}},
                {"properties": {"osm_key": "place", "osm_value": "town", "name": "昆山镇", "county": "无为市", "state": "安徽省", "country": "中国"},
                 "geometry": {"type": "Point", "coordinates": [117.588, 31.028]}},
                {"properties": {"osm_key": "place", "osm_value": "city", "name": "昆山市", "city": "苏州市", "state": "江苏省", "country": "中国"},
                 "geometry": {"type": "Point", "coordinates": [120.976, 31.387]}}
            ]
        });
        let got = parse_photon_place(&kunshan, "昆山").expect("should find 昆山市");
        assert_eq!(got.0, "昆山市");
        assert_eq!(got.1, "江苏省");
        assert!((got.2 - 31.387).abs() < 1e-6);

        // 英文城市名：不要求中文名字匹配，取优先级最高的行政区
        let tokyo = json!({
            "features": [
                {"properties": {"osm_key": "amenity", "osm_value": "studio", "name": "TOKYO-FM", "country": "日本"},
                 "geometry": {"type": "Point", "coordinates": [139.743, 35.683]}},
                {"properties": {"osm_key": "place", "osm_value": "province", "name": "東京都", "country": "日本"},
                 "geometry": {"type": "Point", "coordinates": [139.764, 35.677]}}
            ]
        });
        let got = parse_photon_place(&tokyo, "Tokyo").expect("should find 東京都");
        assert_eq!(got.0, "東京都");
        assert_eq!(got.1, "日本");
    }

    #[test]
    fn feature_switches_control_matching() {
        let mut store = FeatureStore::default();
        // 默认全部关闭：普通玩法不触发，但「功能」菜单始终可用
        assert!(match_feature(&store, "签到").is_none());
        assert!(match_feature(&store, "天气 北京").is_none());
        assert!(matches!(
            match_feature(&store, "功能").map(|h| h.request),
            Some(FeatureRequest::Menu)
        ));
        store.set("weather", true);
        store.set("checkin", true);
        store.set("fortune", true);
        store.set("answer", true);
        store.set("choose", true);
        store.set("hitokoto", true);
        store.set("cat", true);
        store.set("joke", true);
        store.set("compliment", true);
        store.set("dog", true);
        assert!(matches!(
            match_feature(&store, "天气 北京").map(|h| h.request),
            Some(FeatureRequest::Weather(c)) if c == "北京"
        ));
        assert!(matches!(
            match_feature(&store, "签到").map(|h| h.request),
            Some(FeatureRequest::Checkin)
        ));
        assert!(matches!(
            match_feature(&store, "签到排行").map(|h| h.request),
            Some(FeatureRequest::CheckinRank)
        ));
        assert!(matches!(
            match_feature(&store, "今日运势").map(|h| h.request),
            Some(FeatureRequest::Fortune)
        ));
        assert!(matches!(
            match_feature(&store, "答案之书 今天适合早睡吗").map(|h| h.request),
            Some(FeatureRequest::Answer(q)) if q == "今天适合早睡吗"
        ));
        assert!(matches!(
            match_feature(&store, "吃什么").map(|h| h.request),
            Some(FeatureRequest::Eat)
        ));
        assert!(matches!(
            match_feature(&store, "猫猫").map(|h| h.request),
            Some(FeatureRequest::Cat)
        ));
        assert!(matches!(
            match_feature(&store, "一言").map(|h| h.request),
            Some(FeatureRequest::Hitokoto)
        ));
        assert!(matches!(
            match_feature(&store, "夸我").map(|h| h.request),
            Some(FeatureRequest::Compliment)
        ));
        assert!(matches!(
            match_feature(&store, "冷笑话").map(|h| h.request),
            Some(FeatureRequest::Joke)
        ));
        assert!(match_feature(&store, "随便聊聊").is_none());
    }

    #[test]
    fn choose_parsing() {
        assert_eq!(split_options("火锅 烧烤 麻辣烫"), vec!["火锅", "烧烤", "麻辣烫"]);
        assert_eq!(split_options("火锅、烧烤"), vec!["火锅", "烧烤"]);
        assert_eq!(split_options("火锅还是烧烤"), vec!["火锅", "烧烤"]);
        assert_eq!(
            parse_choose("帮我选 火锅 烧烤"),
            Some(vec!["火锅".to_string(), "烧烤".to_string()])
        );
        assert_eq!(parse_choose("你好"), None);
        // 只写「帮我选」没给选项 → 空列表（执行时提示用法）
        assert_eq!(parse_choose("帮我选"), Some(Vec::new()));
    }

    #[test]
    fn beijing_dates() {
        assert_eq!(beijing_day_date(0), (0, "01-01".to_string()));
        // 2026-12-26 00:00:00 北京时间 = 2026-12-25 16:00:00 UTC
        let secs = 1798214400u64; // 2026-12-25 16:00:00 UTC
        assert_eq!(beijing_day_date(secs).1, "12-26");
        let (y, m, d) = civil_from_days(20813); // 2026-12-26
        assert_eq!((y, m, d), (2026, 12, 26));
    }

    #[test]
    fn checkin_streak_flow() {
        let mut store = CheckinStore::default();
        let (msg, changed) = apply_checkin(&mut store, "g@chatroom", "u1", "小明", 100, "12-26");
        assert!(changed);
        assert!(msg.contains("连续签到 1 天"));
        // 同一天再签：不重复计数
        let (msg, changed) = apply_checkin(&mut store, "g@chatroom", "u1", "小明", 100, "12-26");
        assert!(!changed);
        assert!(msg.contains("已经签过到"));
        // 第二天：连续天数 +1，且是今天第 1 个
        let (msg, changed) = apply_checkin(&mut store, "g@chatroom", "u1", "小明", 101, "12-27");
        assert!(changed);
        assert!(msg.contains("连续签到 2 天"));
        assert!(msg.contains("第 1 位签到"));
        // 另一个群友同一天签到：第 2 位
        let (msg, _) = apply_checkin(&mut store, "g@chatroom", "u2", "小红", 101, "12-27");
        assert!(msg.contains("第 2 位签到"));
        // 断签一天再签：连续天数从 1 重新算
        let (msg, changed) = apply_checkin(&mut store, "g@chatroom", "u1", "小明", 103, "12-29");
        assert!(changed);
        assert!(msg.contains("连续签到 1 天"));
        assert!(msg.contains("累计 3 天"));
    }
}