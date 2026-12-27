//! 内置玩法 & 常用功能：一组免费接口 + 本地暖群小游戏，每个功能都有单独开关（features.json）。
//! 只在「群聊」页已启用机器人的群里生效。

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::daemon::{enc, Daemon};
use crate::settings::Settings;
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
        desc: "查今天天气和穿衣建议。默认用 Open-Meteo（免费免 Key）；在「设置」里填好和风天气 API Host / Key 后自动改用和风天气（国内更准，县级市如晋江、石狮也能查）。发「天气 北京」「晋江天气」或「北京天气」；只发「天气」会按机器人所在电脑的 IP 定位当前城市。",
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
    Meta {
        id: "hot",
        name: "每日热搜",
        emoji: "🔥",
        category: "tool",
        desc: "拉取实时热搜榜单前 10 条，随时了解热点。",
        keywords: &["热搜", "今日热搜", "每日热搜"],
        example: "热搜",
        online: true,
    },
    Meta {
        id: "moyu",
        name: "摸鱼人日历",
        emoji: "🐟",
        category: "fun",
        desc: "计算距离周末与下一个节假日的倒计时（纯本地计算）。",
        keywords: &["摸鱼", "摸鱼日历", "摸鱼人日历"],
        example: "摸鱼日历",
        online: false,
    },
    Meta {
        id: "translate",
        name: "中英互译",
        emoji: "🌐",
        category: "tool",
        desc: "自动识别中英文并互译，支持「翻译 内容」「中译英」「英译中」。",
        keywords: &["翻译", "中译英", "英译中"],
        example: "翻译 good morning",
        online: true,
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

/// 一条天气查询：城市（空=按 IP 定位）+ 要查哪天（默认今天）。
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherQuery {
    pub city: String,
    /// 距今天的偏移天数：0=今天，1=明天，2=后天…
    pub day_offset: i64,
    /// 标题里用的日期说法：今日 / 明日 / 后天 / 大后天 / 12-27
    pub label: String,
    /// 日期写得不对或超出范围时的友好提示（有值时直接回复它）
    pub error: Option<String>,
}

impl WeatherQuery {
    fn today(city: String) -> Self {
        WeatherQuery {
            city,
            day_offset: 0,
            label: "今日".to_string(),
            error: None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum FeatureRequest {
    Menu,
    Weather(WeatherQuery),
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
    Hot,
    Moyu,
    Translate { query: String, langpair: String },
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
        if let Some(q) = parse_weather(t) {
            return hit("weather", "天气查询", FeatureRequest::Weather(q));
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
    if store.is_on("hot") && ["热搜", "今日热搜", "每日热搜", "百度热搜", "微博热搜", "热榜"].contains(&t) {
        return hit("hot", "每日热搜", FeatureRequest::Hot);
    }
    if store.is_on("moyu") && ["摸鱼", "摸鱼日历", "摸鱼人日历"].contains(&t) {
        return hit("moyu", "摸鱼人日历", FeatureRequest::Moyu);
    }
    if store.is_on("translate") {
        if let Some((query, langpair)) = parse_translate(t) {
            return hit("translate", "中英互译", FeatureRequest::Translate { query, langpair });
        }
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

/// 从消息里解析天气查询：城市（空串表示按 IP 定位）+ 查哪天（没写就默认今天）。
pub fn parse_weather(text: &str) -> Option<WeatherQuery> {
    parse_weather_at(text, beijing_today_days())
}

/// 同 `parse_weather`，但把「今天」固定为 `today`（自 1970-01-01 起的天数，北京时间），方便单测。
pub fn parse_weather_at(text: &str, today: i64) -> Option<WeatherQuery> {
    let t = text
        .trim()
        .trim_end_matches(|c: char| matches!(c, '?' | '？' | '。' | '!' | '！' | '~' | '～'))
        .trim();
    if t.is_empty() || !t.contains("天气") {
        return None;
    }
    let (rest, when) = strip_weather_when(t, today);
    match when {
        Err(e) => Some(WeatherQuery {
            city: String::new(),
            day_offset: 0,
            label: String::new(),
            error: Some(e),
        }),
        Ok(w) => {
            let city = parse_weather_city(&rest)?;
            match w {
                Some((offset, label)) => Some(WeatherQuery {
                    city,
                    day_offset: offset,
                    label,
                    error: None,
                }),
                None => Some(WeatherQuery::today(city)),
            }
        }
    }
}

/// 北京时间的「今天」，自 1970-01-01 起的天数。
fn beijing_today_days() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    ((secs + 8 * 3600) / 86400) as i64
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { (m - 3) as u64 } else { (m + 9) as u64 };
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// 把用户写的「几月几号」换算成距今天的天数（只接受今天及未来 15 天内）。
fn resolve_weather_date(y_opt: Option<i64>, m: u32, d: u32, today: i64) -> Result<i64, String> {
    const RANGE_TIP: &str = "只能查今天和未来 15 天内的天气，比如：明天泉州天气、12月28日泉州天气";
    if !(1..=12).contains(&m) || d == 0 || d > 31 {
        return Err(format!("日期「{m}月{d}日」不存在，{RANGE_TIP}"));
    }
    let (ty, _, _) = civil_from_days(today);
    if let Some(y) = y_opt {
        if d > days_in_month(y, m) {
            return Err(format!("日期「{y}年{m}月{d}日」不存在，{RANGE_TIP}"));
        }
        let off = days_from_civil(y, m, d) - today;
        if off < 0 {
            return Err(format!("{y}年{m}月{d}日已经过去了，{RANGE_TIP}"));
        }
        if off > 15 {
            return Err(format!("{y}年{m}月{d}日太远了，{RANGE_TIP}"));
        }
        return Ok(off);
    }
    let mut y = ty;
    if d > days_in_month(y, m) {
        return Err(format!("日期「{m}月{d}日」不存在，{RANGE_TIP}"));
    }
    let mut off = days_from_civil(y, m, d) - today;
    if off < 0 {
        // 没写年份且日期已过：按明年算（例如 12 月底问「1月2日」）
        y += 1;
        if d > days_in_month(y, m) {
            return Err(format!("日期「{m}月{d}日」不存在，{RANGE_TIP}"));
        }
        off = days_from_civil(y, m, d) - today;
    }
    if off > 15 {
        return Err(format!("{m}月{d}日太远了，{RANGE_TIP}"));
    }
    Ok(off)
}

fn weekday_num(c: char) -> Option<i64> {
    match c {
        '一' => Some(0),
        '二' => Some(1),
        '三' => Some(2),
        '四' => Some(3),
        '五' => Some(4),
        '六' => Some(5),
        '日' | '天' => Some(6),
        _ => None,
    }
}

/// 从消息里把「哪天」这个词摘掉，返回 (剩下的文本, 日期结果)。
/// 日期结果：Ok(None)=没写日期（默认今天）；Ok(Some((偏移天数, 标题日期)))；Err=日期不合法。
fn strip_weather_when(
    t: &str,
    today: i64,
) -> (String, Result<Option<(i64, String)>, String>) {
    // 1) 相对日期词：大后天 / 明天 / 明日 / 后天 / 今天 / 今日（取最先出现的一个，长词优先）
    const REL: &[(&str, i64, &str)] = &[
        ("大后天", 3, "大后天"),
        ("明天", 1, "明日"),
        ("明日", 1, "明日"),
        ("后天", 2, "后天"),
        ("今天", 0, "今日"),
        ("今日", 0, "今日"),
    ];
    let mut best: Option<(usize, usize, i64, &str)> = None;
    for (kw, off, label) in REL {
        if let Some(pos) = t.find(kw) {
            let better = match best {
                None => true,
                Some((bp, bl, _, _)) => pos < bp || (pos == bp && kw.len() > bl),
            };
            if better {
                best = Some((pos, kw.len(), *off, label));
            }
        }
    }
    if let Some((pos, len, off, label)) = best {
        let mut rest = String::new();
        rest.push_str(&t[..pos]);
        rest.push(' ');
        rest.push_str(&t[pos + len..]);
        return (rest, Ok(Some((off, label.to_string()))));
    }

    // 2) 星期几：周六 / 星期六 / 礼拜天
    let chars: Vec<(usize, char)> = t.char_indices().collect();
    for i in 0..chars.len() {
        let (idx, c) = chars[i];
        let (skip, wd_idx) = if c == '周' || c == '星' || c == '礼' {
            if c == '周' {
                (1, i + 1)
            } else if c == '星' && i + 2 < chars.len() && chars[i + 1].1 == '期' {
                (2, i + 2)
            } else if c == '礼' && i + 2 < chars.len() && chars[i + 1].1 == '拜' {
                (2, i + 2)
            } else {
                continue;
            }
        } else {
            continue;
        };
        if let Some(&(_, wc)) = chars.get(wd_idx) {
            if let Some(target) = weekday_num(wc) {
                let end = chars[wd_idx].0 + wc.len_utf8();
                let today_w = (today + 3).rem_euclid(7);
                let off = (target - today_w).rem_euclid(7);
                let (_y, m, d) = civil_from_days(today + off);
                let mut rest = String::new();
                rest.push_str(&t[..idx]);
                rest.push(' ');
                rest.push_str(&t[end..]);
                let label = format!("{m:02}-{d:02}");
                let _ = skip;
                return (rest, Ok(Some((off, label))));
            }
        }
    }

    // 3) 具体日期：2026-12-27 / 2026年12月27日 / 12月27日 / 12月27号 / 12-27 / 12/27
    let bytes = t.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        let read_num = |from: usize| -> (i64, usize) {
            let mut j = from;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            (t[from..j].parse::<i64>().unwrap_or(0), j)
        };
        let (n1, j1) = read_num(i);
        let rest1 = &t[j1..];
        // 12月27日
        if rest1.starts_with('月') && n1 >= 1 && n1 <= 12 && j1 - start <= 2 {
            let (d, j2) = read_num(j1 + '月'.len_utf8());
            if j2 > j1 + '月'.len_utf8() && d >= 1 && d <= 31 {
                let mut end = j2;
                for suf in ["日", "号"] {
                    if t[end..].starts_with(suf) {
                        end += suf.len();
                    }
                }
                let mut rest = String::new();
                rest.push_str(&t[..start]);
                rest.push(' ');
                rest.push_str(&t[end..]);
                return match resolve_weather_date(None, n1 as u32, d as u32, today) {
                    Ok(off) => (rest, Ok(Some((off, format!("{:02}-{:02}", n1, d))))),
                    Err(e) => (rest, Err(e)),
                };
            }
        }
        // 2026-12-27 / 2026/12/27 / 2026年12月27日
        let sep_year_len = if rest1.starts_with('年') {
            '年'.len_utf8()
        } else if rest1.starts_with('-') || rest1.starts_with('/') {
            1
        } else {
            0
        };
        if sep_year_len > 0 && j1 - start == 4 {
            let m_start = j1 + sep_year_len;
            let (m, j2) = read_num(m_start);
            if j2 > m_start && (1..=12).contains(&m) {
                let tail = &t[j2..];
                let sep2_len = if tail.starts_with('月') {
                    '月'.len_utf8()
                } else if tail.starts_with('-') || tail.starts_with('/') {
                    1
                } else {
                    0
                };
                if sep2_len > 0 {
                    let d_start = j2 + sep2_len;
                    let (d, j3) = read_num(d_start);
                    if j3 > d_start && (1..=31).contains(&d) {
                        let mut end = j3;
                        for suf in ["日", "号"] {
                            if t[end..].starts_with(suf) {
                                end += suf.len();
                            }
                        }
                        let mut rest = String::new();
                        rest.push_str(&t[..start]);
                        rest.push(' ');
                        rest.push_str(&t[end..]);
                        return match resolve_weather_date(Some(n1), m as u32, d as u32, today) {
                            Ok(off) => (rest, Ok(Some((off, format!("{n1}-{m:02}-{d:02}"))))),
                            Err(e) => (rest, Err(e)),
                        };
                    }
                }
            }
        }
        // 12-27 / 12/27
        if (rest1.starts_with('-') || rest1.starts_with('/')) && j1 - start <= 2 && n1 >= 1 && n1 <= 12 {
            let (d, j2) = read_num(j1 + 1);
            if j2 > j1 + 1 && d >= 1 && d <= 31 {
                let mut rest = String::new();
                rest.push_str(&t[..start]);
                rest.push(' ');
                rest.push_str(&t[j2..]);
                return match resolve_weather_date(None, n1 as u32, d as u32, today) {
                    Ok(off) => (rest, Ok(Some((off, format!("{:02}-{:02}", n1, d))))),
                    Err(e) => (rest, Err(e)),
                };
            }
        }
        i = j1.max(i + 1);
    }

    (t.to_string(), Ok(None))
}

/// 从去掉日期词后的文本里解析城市（空串表示按 IP 定位）。
fn parse_weather_city(raw: &str) -> Option<String> {
    let t = raw
        .trim()
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '：' | ':' | '，' | ',' | '、'))
        .trim();
    let t_lead = t.trim_start_matches(|c: char| matches!(c, '的' | ' '));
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
        "现在天气",
        "现在天气怎么样",
    ];
    if t_lead.is_empty() || NO_CITY.contains(&t_lead) {
        return Some(String::new());
    }
    let chatty = |s: &str| {
        s.chars()
            .any(|c| matches!(c, '真' | '很' | '太' | '好' | '不' | '挺' | '也' | '还' | '啥' | '呢' | '啊' | '呀' | '吧' | '么'))
    };

    // 「天气 北京」「天气：北京」「查天气 北京」「天气北京」
    for p in ["天气查询", "天气预报", "查天气", "天气"] {
        if let Some(rest) = t_lead.strip_prefix(p) {
            const SEPS: &[char] = &[' ', '\t', '：', ':', '，', ',', '-', '—'];
            let r = rest.trim_start_matches(SEPS).trim();
            let had_sep = r.len() != rest.len();
            if !r.is_empty()
                && r.chars().count() <= 16
                && !r.contains("怎么样")
                && !r.contains("如何")
                && !r.contains("吗")
                && !r.contains("天气")
                && (had_sep || !chatty(r))
            {
                return Some(clean_city(r));
            }
        }
    }

    // 「北京天气」「北京的天气」「北京天气预报」
    for suffix in ["天气预报", "的天气", "天气"] {
        if let Some(prefix) = t_lead.strip_suffix(suffix) {
            let city = prefix.trim().trim_end_matches(|c: char| matches!(c, '的' | ' '));
            if !city.is_empty()
                && city.chars().count() <= 12
                && !city.contains("天气")
                && !city.contains("怎么样")
                && !city.contains("如何")
                && !chatty(city)
            {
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
        FeatureRequest::Weather(q) => {
            let settings = {
                let state = app.state::<AppState>();
                let s = state.settings.lock().unwrap().clone();
                s
            };
            run_weather(&daemon.http, &q, &settings).await
        }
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
        FeatureRequest::Hot => run_hot(&daemon.http).await,
        FeatureRequest::Moyu => FeatureAction::Text(moyu_text_at(now_unix())),
        FeatureRequest::Translate { query, langpair } => {
            run_translate(&daemon.http, &query, &langpair).await
        }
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

async fn run_weather(
    http: &reqwest::Client,
    q: &WeatherQuery,
    settings: &Settings,
) -> FeatureAction {
    FeatureAction::Text(weather_text(http, q, settings).await)
}

/// 「设置 → 测试天气」用：把输入当作城市名（留空=按 IP 定位），查今天天气。
pub fn weather_query_for(city: &str) -> WeatherQuery {
    WeatherQuery::today(city.trim().to_string())
}

/// 拼天气标题行：`{emoji} {地点} {今日/明日/后天/日期}天气（省 市） 12-27`。
fn weather_heading(emoji: &str, place: &str, region: &str, q: &WeatherQuery, date: &str) -> String {
    let label = if q.label.is_empty() { "今日" } else { q.label.as_str() };
    let mut head = match label {
        "今日" | "明日" | "后天" | "大后天" => format!("{emoji} {place} {label}天气"),
        l => format!("{emoji} {place} {l} 天气"),
    };
    if !region.is_empty() {
        head.push_str(&format!("（{region}）"));
    }
    if !date.is_empty() && !label.contains(date) {
        head.push_str(&format!(" {date}"));
    }
    head
}

fn weather_rain(pop: f64) -> String {
    if pop >= 50.0 {
        format!(" · 降水概率 {pop:.0}%（记得带伞☔）")
    } else if pop > 0.0 {
        format!(" · 降水概率 {pop:.0}%")
    } else {
        String::new()
    }
}

/// 查询天气并拼好回复文案（内置玩法与「设置 → 测试天气」共用）。
/// 默认查今天；`q.day_offset` > 0 时查对应日期的预报。
pub async fn weather_text(http: &reqwest::Client, q: &WeatherQuery, settings: &Settings) -> String {
    if let Some(e) = &q.error {
        return e.clone();
    }
    if !(0..=15).contains(&q.day_offset) {
        return "只能查今天和未来 15 天内的天气，比如：明天泉州天气、12月28日泉州天气".to_string();
    }
    if settings.use_qweather() {
        if !settings.qweather_ready() {
            return "还没配置和风天气：打开「设置」页填好 API Host 和 API Key，或把天气数据源改成 Open-Meteo。".to_string();
        }
        return match weather_text_qweather(http, q, settings).await {
            Ok(text) => text,
            Err(e) => format!(
                "和风天气查询失败（{e}）。可以到「设置」页检查 API Host / API Key，或把天气数据源改成 Open-Meteo。"
            ),
        };
    }
    weather_text_openmeteo(http, q).await
}

async fn weather_text_openmeteo(http: &reqwest::Client, q: &WeatherQuery) -> String {
    let (place, region, lat, lon) = match locate_city(http, &q.city).await {
        Ok(v) => v,
        Err(e) => return e,
    };
    let idx = q.day_offset.max(0);
    let days = (idx + 1).clamp(1, 16);
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m&daily=temperature_2m_max,temperature_2m_min,precipitation_probability_max,weather_code&timezone=auto&forecast_days={days}"
    );
    let v = match fetch_json(http, &url).await {
        Ok(v) => v,
        Err(e) => return format!("天气接口暂时不可用（{e}），稍后再试试～"),
    };
    let i = idx.to_string();
    let tmax = fnum(&v, &format!("/daily/temperature_2m_max/{i}"), f64::NAN);
    let tmin = fnum(&v, &format!("/daily/temperature_2m_min/{i}"), f64::NAN);
    if tmin.is_nan() || tmax.is_nan() {
        return "没查到那天的天气预报（可能超出可查范围了），换个近一点的日期试试～".to_string();
    }
    let pop = fnum(&v, &format!("/daily/precipitation_probability_max/{i}"), 0.0);
    let day_code = v
        .pointer(&format!("/daily/weather_code/{i}"))
        .and_then(|x| x.as_i64())
        .unwrap_or(0);
    let date = v
        .pointer(&format!("/daily/time/{i}"))
        .and_then(|x| x.as_str())
        .and_then(|s| s.get(s.len().saturating_sub(5)..))
        .unwrap_or("");
    let emoji = weather_emoji(day_code);
    let desc = weather_desc(day_code);
    let rain = weather_rain(pop);
    let head = weather_heading(emoji, &place, &region, q, date);
    if q.day_offset == 0 {
        let temp = fnum(&v, "/current/temperature_2m", 0.0);
        let feels = fnum(&v, "/current/apparent_temperature", temp);
        let hum = fnum(&v, "/current/relative_humidity_2m", 0.0);
        let wind = fnum(&v, "/current/wind_speed_10m", 0.0);
        let code = v
            .pointer("/current/weather_code")
            .and_then(|x| x.as_i64())
            .unwrap_or(day_code);
        format!(
            "{head}\n当前：{} {temp:.1}℃（体感 {feels:.1}℃）\n湿度 {hum:.0}% · 风速 {wind:.1} km/h\n今日：{tmin:.1}℃ ~ {tmax:.1}℃{rain}\n{}\n数据来源：Open-Meteo",
            weather_desc(code),
            clothing_advice(tmin)
        )
    } else {
        format!(
            "{head}\n预报：{desc} {tmin:.1}℃ ~ {tmax:.1}℃{rain}\n{}\n数据来源：Open-Meteo",
            clothing_advice(tmin)
        )
    }
}

// ----------------------------- 和风天气（QWeather）-----------------------------

fn qweather_base(host: &str) -> String {
    let h = host.trim().trim_end_matches('/');
    if h.starts_with("http://") || h.starts_with("https://") {
        h.to_string()
    } else {
        format!("https://{h}")
    }
}

fn qweather_err_text(status: u16, body: &str) -> String {
    let title = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/title")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    let reason = match status {
        400 => "参数或城市不对",
        401 => "API Key 认证失败，请检查 API Key",
        403 => "API Host 不对、没有权限或额度不足，请检查 API Host / Key",
        404 => "接口路径不存在",
        429 => "请求太频繁或额度用完了，稍后再试",
        _ => "接口返回异常",
    };
    if title.is_empty() {
        format!("HTTP {status}（{reason}）")
    } else {
        format!("HTTP {status} {title}（{reason}）")
    }
}

async fn qweather_get(
    http: &reqwest::Client,
    settings: &Settings,
    path: &str,
) -> Result<Value, String> {
    let url = format!("{}{}", qweather_base(&settings.qweather_host), path);
    let resp = http
        .get(&url)
        .timeout(Duration::from_secs(10))
        .header("X-QW-Api-Key", settings.qweather_key.trim())
        .header("User-Agent", "wxbot/0.9")
        .header("Accept", "application/json")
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
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(qweather_err_text(status.as_u16(), &body));
    }
    serde_json::from_str::<Value>(&body).map_err(|e| format!("解析接口返回失败：{e}"))
}

fn qweather_name_matches(query: &str, name: &str) -> bool {
    let q = query
        .trim()
        .trim_end_matches(|c| matches!(c, '市' | '县' | '区' | '省'));
    let n = name
        .trim()
        .trim_end_matches(|c| matches!(c, '市' | '县' | '区' | '省'));
    !q.is_empty() && !n.is_empty() && (n == q || n.contains(q) || q.contains(n))
}

fn json_code(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// 从和风 GeoAPI `/geo/v2/city/lookup` 的返回里挑出城市。
/// 返回 (名称, 所属省市, 纬度, 经度)。
pub fn parse_qweather_city(v: &Value, query: &str) -> Option<(String, String, f64, f64)> {
    let locs = v.get("location")?.as_array()?;
    let cjk = has_cjk(query);
    let chosen = locs
        .iter()
        .find(|it| {
            it.get("name")
                .and_then(|x| x.as_str())
                .map(|n| qweather_name_matches(query, n))
                .unwrap_or(false)
        })
        .or_else(|| if cjk { None } else { locs.first() })?;
    let name = chosen
        .get("name")
        .and_then(|x| x.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())?
        .to_string();
    let f = |key: &str| -> Option<f64> {
        chosen.get(key).and_then(|x| {
            x.as_str()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .or_else(|| x.as_f64())
        })
    };
    let lat = f("lat")?;
    let lon = f("lon")?;
    let mut parts: Vec<String> = Vec::new();
    for key in ["adm1", "adm2"] {
        if let Some(r) = chosen.get(key).and_then(|x| x.as_str()) {
            let r = r.trim();
            if !r.is_empty() && r != name && !parts.iter().any(|x| x == r) {
                parts.push(r.to_string());
            }
        }
    }
    Some((name, parts.join(" "), lat, lon))
}

async fn qweather_locate(
    http: &reqwest::Client,
    settings: &Settings,
    city: &str,
) -> Result<(String, String, f64, f64), String> {
    let city = city.trim();
    if city.is_empty() {
        // 不带城市：沿用 IP 定位（ipwho.is），拿到经纬度后直接查和风天气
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
    let path = format!(
        "/geo/v2/city/lookup?location={}&lang=zh&number=10",
        enc(city)
    );
    let v = qweather_get(http, settings, &path).await?;
    parse_qweather_city(&v, city)
        .ok_or_else(|| format!("和风天气没找到城市「{city}」，换个写法试试，比如：天气 北京"))
}

fn qweather_emoji(code: &str) -> &'static str {
    let n: i64 = code.parse().unwrap_or(0);
    match n {
        100 | 150 => "☀️",
        101..=103 | 151..=153 => "🌤️",
        104 => "☁️",
        302..=304 => "⛈️",
        300 | 301 | 350 | 351 => "🌦️",
        305..=318 | 399 => "🌧️",
        400..=410 | 456 | 457 | 499 => "❄️",
        500 | 501 | 509 | 510 | 514 | 515 => "🌫️",
        502 | 511..=513 => "🌫️",
        503 | 504 | 507 | 508 => "🏜️",
        900 => "🔥",
        901 => "🥶",
        _ => "🌤️",
    }
}

async fn weather_text_qweather(
    http: &reqwest::Client,
    q: &WeatherQuery,
    settings: &Settings,
) -> Result<String, String> {
    let (place, region, lat, lon) = qweather_locate(http, settings, &q.city).await?;
    let idx = q.day_offset.max(0);
    let cur = qweather_get(
        http,
        settings,
        &format!("/weather/v1/current/{lat:.2}/{lon:.2}?localTime=true&lang=zh"),
    )
    .await?;
    let days_n = idx + 1;
    let daily_url = format!(
        "/weather/v1/daily/{lat:.2}/{lon:.2}?days={days_n}&localTime=true&lang=zh"
    );
    // 查今天时每日预报拿不到也没关系（用实时数据兜底）；查未来日期时拿不到就要报错
    let day = if idx > 0 {
        Some(qweather_get(http, settings, &daily_url).await?)
    } else {
        qweather_get(http, settings, &daily_url).await.ok()
    };
    let d0 = day.as_ref().and_then(|d| d.pointer(&format!("/days/{idx}")));
    if idx > 0 && d0.is_none() {
        return Err(format!(
            "没查到{}的预报（可能超出和风当前套餐可查天数）",
            q.label
        ));
    }

    let temp = fnum(&cur, "/temperature/value", 0.0);
    let feels = fnum(&cur, "/feelsLike/value", temp);
    let hum = fnum(&cur, "/humidity", 0.0) * 100.0;
    let wind_kmh = fnum(&cur, "/wind/speed/value", 0.0) * 3.6;
    let scale = cur
        .pointer("/wind/scale")
        .and_then(|x| x.as_i64())
        .unwrap_or(0);
    let cur_code = json_code(cur.pointer("/condition/code"));
    let cur_text_raw = cur
        .pointer("/condition/text")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let cur_text = if cur_text_raw.is_empty() {
        "多云".to_string()
    } else {
        cur_text_raw
    };

    let (tmax, tmin, pop, day_code, day_text, date) = match d0 {
        Some(d0) => {
            let tmax = fnum(d0, "/temperatureMax/value", temp);
            let tmin = fnum(d0, "/temperatureMin/value", temp);
            let p_day = fnum(d0, "/daytime/precipitation/probability", 0.0);
            let p_night = fnum(d0, "/nighttime/precipitation/probability", 0.0);
            let pop = (p_day.max(p_night) * 100.0).clamp(0.0, 100.0);
            let day_code = {
                let c = json_code(d0.pointer("/daytime/condition/code"));
                if c.is_empty() { cur_code.clone() } else { c }
            };
            let day_text = d0
                .pointer("/daytime/condition/text")
                .and_then(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| cur_text.clone());
            let date = d0
                .pointer("/forecastStartTime")
                .and_then(|x| x.as_str())
                .and_then(|s| s.get(5..10))
                .unwrap_or("")
                .to_string();
            (tmax, tmin, pop, day_code, day_text, date)
        }
        None => (temp, temp, f64::NAN, cur_code.clone(), cur_text.clone(), String::new()),
    };
    let emoji = qweather_emoji(&day_code);
    let head = weather_heading(emoji, &place, &region, q, &date);
    let rain = if pop.is_nan() { String::new() } else { weather_rain(pop) };
    if idx == 0 {
        let wind = if scale > 0 {
            format!("风速 {wind_kmh:.1} km/h（{scale} 级）")
        } else {
            format!("风速 {wind_kmh:.1} km/h")
        };
        Ok(format!(
            "{head}\n当前：{cur_text} {temp:.1}℃（体感 {feels:.1}℃）\n湿度 {hum:.0}% · {wind}\n今日：{tmin:.1}℃ ~ {tmax:.1}℃{rain}\n{}\n数据来源：和风天气",
            clothing_advice(tmin)
        ))
    } else {
        Ok(format!(
            "{head}\n预报：{day_text} {tmin:.1}℃ ~ {tmax:.1}℃{rain}\n{}\n数据来源：和风天气",
            clothing_advice(tmin)
        ))
    }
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

pub(crate) async fn sender_name(app: &AppHandle, daemon: &Daemon, account: &str, sender: &str) -> String {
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

// 每日热搜 ------------------------------------------------------------

pub fn parse_baidu_hot(v: &Value) -> Vec<String> {
    let mut items = Vec::new();
    if let Some(arr) = v.pointer("/data/cards/0/content/0/content").and_then(|x| x.as_array()) {
        for entry in arr {
            if let Some(word) = entry.get("word").and_then(|x| x.as_str()) {
                let w = word.trim();
                if !w.is_empty() {
                    items.push(w.to_string());
                }
            }
            if items.len() >= 10 {
                break;
            }
        }
    }
    items
}

pub fn parse_toutiao_hot(v: &Value) -> Vec<String> {
    let mut items = Vec::new();
    if let Some(arr) = v.get("data").and_then(|x| x.as_array()) {
        for entry in arr {
            if let Some(title) = entry.get("Title").and_then(|x| x.as_str()) {
                let t = title.trim();
                if !t.is_empty() {
                    items.push(t.to_string());
                }
            }
            if items.len() >= 10 {
                break;
            }
        }
    }
    items
}

async fn run_hot(http: &reqwest::Client) -> FeatureAction {
    let mut source = "百度热搜";
    let mut list = match fetch_json(http, "https://top.baidu.com/api/board?platform=wise&tab=realtime").await {
        Ok(v) => parse_baidu_hot(&v),
        Err(_) => Vec::new(),
    };
    if list.is_empty() {
        source = "头条热榜";
        if let Ok(v) = fetch_json(http, "https://www.toutiao.com/hot-event/hot-board/?origin=toutiao_pc").await {
            list = parse_toutiao_hot(&v);
        }
    }
    if list.is_empty() {
        return FeatureAction::Text("热搜接口暂时不可用，稍后再试～".to_string());
    }
    let (_d, date) = beijing_day_date(now_unix());
    let mut out = format!("🔥 今日热搜 TOP{}（{date} · {source}）\n", list.len());
    for (i, title) in list.iter().enumerate() {
        out.push_str(&format!("{}. {title}\n", i + 1));
    }
    FeatureAction::Text(out.trim_end().to_string())
}

// 摸鱼人日历 ----------------------------------------------------------

const MOYU_QUOTES: &[&str] = &[
    "工作再累，一定不要忘记摸鱼哦！",
    "有事没事起身去茶水间、去厕所、去廊道走走，别老在工位上坐着。",
    "上班是帮老板赚钱，摸鱼才是赚老板的钱！",
    "喝杯水，伸个懒腰，距离下班又近了一分钟。",
    "保持好心情，摸鱼也要摸得从容优雅～",
];

pub fn moyu_text_at(unix_secs: u64) -> String {
    let (today_u, date) = beijing_day_date(unix_secs);
    let today = today_u as i64;
    let (year, _m, _d) = civil_from_days(today);
    let wd = (today + 3).rem_euclid(7); // 0=周一 .. 6=周日
    let wd_name = match wd {
        0 => "周一",
        1 => "周二",
        2 => "周三",
        3 => "周四",
        4 => "周五",
        5 => "周六",
        _ => "周日",
    };
    let weekend_line = if wd >= 5 {
        "🎉 今天就是周末啦，好好休息！".to_string()
    } else {
        format!("🛋️ 距离周末还有：{} 天", 5 - wd)
    };

    // 常见节假日（公历固定 + 2026/2027 春节/清明/端午/中秋）
    let holidays: Vec<(&str, i64)> = vec![
        ("元旦", days_from_civil(year, 1, 1)),
        ("元旦", days_from_civil(year + 1, 1, 1)),
        ("春节", days_from_civil(2026, 2, 17)),
        ("清明节", days_from_civil(2026, 4, 5)),
        ("劳动节", days_from_civil(year, 5, 1)),
        ("劳动节", days_from_civil(year + 1, 5, 1)),
        ("端午节", days_from_civil(2026, 6, 19)),
        ("中秋节", days_from_civil(2026, 9, 25)),
        ("国庆节", days_from_civil(year, 10, 1)),
        ("国庆节", days_from_civil(year + 1, 10, 1)),
        ("春节", days_from_civil(2027, 2, 6)),
        ("清明节", days_from_civil(2027, 4, 5)),
        ("端午节", days_from_civil(2027, 6, 9)),
        ("中秋节", days_from_civil(2027, 9, 15)),
    ];
    let mut upcoming: Vec<(&str, i64)> = holidays
        .into_iter()
        .filter_map(|(name, d)| {
            let diff = d - today;
            if diff >= 0 { Some((name, diff)) } else { None }
        })
        .collect();
    upcoming.sort_by_key(|x| x.1);
    let mut seen_names: std::collections::HashSet<&str> = std::collections::HashSet::new();
    upcoming.retain(|x| seen_names.insert(x.0));

    let mut hol_lines = Vec::new();
    for (name, diff) in upcoming.into_iter().take(4) {
        if diff == 0 {
            hol_lines.push(format!("🎊 今天就是{name}！"));
        } else {
            hol_lines.push(format!("📅 距离{name}还有：{diff} 天"));
        }
    }

    let quote = MOYU_QUOTES[(today as usize) % MOYU_QUOTES.len()];
    format!(
        "🐟 摸鱼人日历（{year}-{date} {wd_name}）\n{quote}\n{weekend_line}\n{}",
        hol_lines.join("\n")
    )
}

// 中英互译 ------------------------------------------------------------

pub fn parse_translate(text: &str) -> Option<(String, String)> {
    let t = text.trim();
    for (prefix, fixed_pair) in [
        ("中译英", Some("zh-CN|en")),
        ("英译中", Some("en|zh-CN")),
        ("翻译", None),
    ] {
        if let Some(rest) = t.strip_prefix(prefix) {
            let q = rest
                .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '：' | ':' | '，' | ','))
                .trim();
            if q.is_empty() {
                return Some((String::new(), String::new()));
            }
            let pair = if let Some(p) = fixed_pair {
                p.to_string()
            } else {
                let has_cjk = q.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
                if has_cjk {
                    "zh-CN|en".to_string()
                } else {
                    "en|zh-CN".to_string()
                }
            };
            return Some((q.chars().take(300).collect(), pair));
        }
    }
    None
}

async fn run_translate(http: &reqwest::Client, query: &str, langpair: &str) -> FeatureAction {
    if query.trim().is_empty() {
        return FeatureAction::Text("🌐 用法：翻译 要翻译的内容（支持中英互译）\n例如：翻译 good morning 或 翻译 今天天气真好".to_string());
    }
    let url = format!(
        "https://api.mymemory.translated.net/get?q={}&langpair={}",
        enc(query),
        enc(langpair)
    );
    let v = match fetch_json(http, &url).await {
        Ok(v) => v,
        Err(e) => return FeatureAction::Text(format!("翻译接口开小差了（{e}），稍后再试～")),
    };
    let translated = v
        .pointer("/responseData/translatedText")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if translated.is_empty() {
        return FeatureAction::Text("没拿到翻译结果，换句话试试～".to_string());
    }
    FeatureAction::Text(format!("🌐 翻译结果\n原文：{query}\n译文：{translated}"))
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
        // 固定「今天」= 2026-12-26（周六），验证相对日期 / 星期 / 具体日期
        let today = days_from_civil(2026, 12, 26);
        let q = |text: &str| parse_weather_at(text, today).expect(text);

        let w = q("天气");
        assert_eq!((w.city.as_str(), w.day_offset), ("", 0));
        assert_eq!(w.label, "今日");
        let w = q("今天天气怎么样？");
        assert_eq!((w.city.as_str(), w.day_offset), ("", 0));
        let w = q("天气 北京");
        assert_eq!((w.city.as_str(), w.day_offset), ("北京", 0));
        let w = q("天气：上海");
        assert_eq!(w.city, "上海");
        let w = q("查天气 广州");
        assert_eq!(w.city, "广州");
        let w = q("深圳天气");
        assert_eq!(w.city, "深圳");
        let w = q("杭州的天气");
        assert_eq!(w.city, "杭州");
        let w = q("成都天气预报");
        assert_eq!(w.city, "成都");
        // 县级市：「晋江天气」要能解析出城市「晋江」
        assert_eq!(q("晋江天气").city, "晋江");
        assert_eq!(q("天气 晋江市").city, "晋江");
        // 不带「天气」两个字、或者是在闲聊，不触发
        assert!(parse_weather_at("北京", today).is_none());
        assert!(parse_weather_at("今天天气真不错", today).is_none());
        assert!(parse_weather_at("明天会下雨吗", today).is_none());

        // 明天 / 后天 / 大后天（默认只查今天，写了才查别的日期）
        let w = q("明天泉州天气");
        assert_eq!((w.city.as_str(), w.day_offset, w.label.as_str()), ("泉州", 1, "明日"));
        let w = q("泉州明天天气");
        assert_eq!((w.city.as_str(), w.day_offset), ("泉州", 1));
        let w = q("后天晋江天气");
        assert_eq!((w.city.as_str(), w.day_offset, w.label.as_str()), ("晋江", 2, "后天"));
        let w = q("大后天石狮天气");
        assert_eq!((w.city.as_str(), w.day_offset, w.label.as_str()), ("石狮", 3, "大后天"));
        let w = q("明天天气");
        assert_eq!((w.city.as_str(), w.day_offset), ("", 1));
        let w = q("明天天气怎么样");
        assert_eq!((w.city.as_str(), w.day_offset), ("", 1));

        // 具体日期：12月28日 / 12-28 / 12/28 / 2026年12月27日 / 带年份的横杠写法
        let w = q("12月28日泉州天气");
        assert_eq!((w.city.as_str(), w.day_offset, w.label.as_str()), ("泉州", 2, "12-28"));
        let w = q("泉州12月28号天气");
        assert_eq!((w.city.as_str(), w.day_offset, w.label.as_str()), ("泉州", 2, "12-28"));
        let w = q("12-28 厦门天气");
        assert_eq!((w.city.as_str(), w.day_offset), ("厦门", 2));
        let w = q("12/28 厦门天气");
        assert_eq!((w.city.as_str(), w.day_offset), ("厦门", 2));
        let w = q("2026年12月27日福州天气");
        assert_eq!((w.city.as_str(), w.day_offset, w.label.as_str()), ("福州", 1, "2026-12-27"));
        let w = q("2026-12-29 福州天气");
        assert_eq!((w.city.as_str(), w.day_offset), ("福州", 3));
        // 12 月底没写年份的「1月2日」按明年算
        let w = q("1月2日泉州天气");
        assert_eq!((w.city.as_str(), w.day_offset, w.label.as_str()), ("泉州", 7, "01-02"));

        // 星期几：2026-12-26 是周六
        let w = q("周六泉州天气");
        assert_eq!((w.city.as_str(), w.day_offset), ("泉州", 0));
        let w = q("星期日泉州天气");
        assert_eq!((w.city.as_str(), w.day_offset), ("泉州", 1));
        let w = q("礼拜一晋江天气");
        assert_eq!((w.city.as_str(), w.day_offset), ("晋江", 2));

        // 日期不合法 / 太远：给出友好提示
        let w = q("2月30日泉州天气");
        assert!(w.error.is_some(), "2月30日应该报错");
        let w = q("12月20日泉州天气");
        assert!(w.error.is_some(), "已过去的日期应该报错");
        let w = q("12月28日泉州天气");
        assert!(w.error.is_none());
        let w = parse_weather_at("2027年3月1日泉州天气", today).unwrap();
        assert!(w.error.is_some(), "超过 15 天应该报错");
    }

    #[test]
    fn beijing_today_matches_calendar() {
        // 自检日期换算：1970-01-01=0；2026-12-26 应为周六
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        let d = days_from_civil(2026, 12, 26);
        assert_eq!((d + 3).rem_euclid(7), 5);
        let (y, m, dd) = civil_from_days(d);
        assert_eq!((y, m, dd), (2026, 12, 26));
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
    fn qweather_city_lookup_parsing() {
        let geo = json!({
            "code": "200",
            "location": [
                {"name": "晋江", "id": "101230509", "lat": "24.78000", "lon": "118.55000", "adm2": "泉州", "adm1": "福建省", "country": "中国"},
                {"name": "晋州", "id": "101090107", "lat": "38.03000", "lon": "115.04000", "adm2": "石家庄", "adm1": "河北省", "country": "中国"}
            ]
        });
        let got = parse_qweather_city(&geo, "晋江").expect("should pick 晋江");
        assert_eq!(got.0, "晋江");
        assert_eq!(got.1, "福建省 泉州");
        assert!((got.2 - 24.78).abs() < 1e-6);
        assert!((got.3 - 118.55).abs() < 1e-6);
        // 中文查不到同名城市时不能瞎选别的城市
        assert!(parse_qweather_city(&geo, "石狮").is_none());
        // 英文查询直接取第一条
        let en = json!({"location": [{"name": "Tokyo", "lat": "35.68", "lon": "139.76", "adm1": "Tokyo", "country": "Japan"}]});
        let got = parse_qweather_city(&en, "Tokyo").unwrap();
        assert_eq!(got.0, "Tokyo");
        assert_eq!(got.1, "");
    }

    #[test]
    fn qweather_emoji_and_error_text() {
        assert_eq!(qweather_emoji("100"), "☀️");
        assert_eq!(qweather_emoji("305"), "🌧️");
        assert_eq!(qweather_emoji("400"), "❄️");
        assert_eq!(qweather_emoji("302"), "⛈️");
        assert!(qweather_err_text(401, r#"{"error":{"title":"Unauthorized"}}"#).contains("Unauthorized"));
        assert!(qweather_err_text(403, "").contains("HTTP 403"));
        assert!(qweather_err_text(429, "").contains("429"));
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
            Some(FeatureRequest::Weather(w)) if w.city == "北京" && w.day_offset == 0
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

    #[test]
    fn hot_moyu_and_translate_parsers() {
        let baidu = json!({
            "data": {"cards": [{"content": [{"content": [
                {"word": "热点一"},
                {"word": "热点二"}
            ]}]}]}
        });
        assert_eq!(parse_baidu_hot(&baidu), vec!["热点一", "热点二"]);

        let toutiao = json!({"data": [{"Title": "头条一"}, {"Title": "头条二"}]});
        assert_eq!(parse_toutiao_hot(&toutiao), vec!["头条一", "头条二"]);

        let moyu = moyu_text_at(1798214400u64); // 2026-12-26 周六
        assert!(moyu.contains("摸鱼人日历"));
        assert!(moyu.contains("周末"));

        assert_eq!(
            parse_translate("翻译 hello world"),
            Some(("hello world".to_string(), "en|zh-CN".to_string()))
        );
        assert_eq!(
            parse_translate("翻译：你好世界"),
            Some(("你好世界".to_string(), "zh-CN|en".to_string()))
        );
        assert_eq!(
            parse_translate("中译英 早上好"),
            Some(("早上好".to_string(), "zh-CN|en".to_string()))
        );
        assert_eq!(parse_translate("今天天气"), None);
    }
}