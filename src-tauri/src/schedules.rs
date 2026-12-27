//! 定时发送：给规则、素材或自定义文案设置日期 + 时间，支持一次性或周期循环（每天 / 工作日 / 每周）。
//! 数据保存在 schedules.json。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::daemon::Daemon;
use crate::AppState;

fn default_repeat() -> String {
    "none".to_string()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn new_id() -> String {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("sched-{t}")
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    #[serde(default)]
    pub id: String,
    /// 展示用的标题
    #[serde(default)]
    pub title: String,
    /// 发送类型：rule = 按某条回复规则发送；forward = 转发素材；text = 自定义直发文案
    #[serde(default)]
    pub kind: String,
    /// kind == "rule" 时对应的规则 id
    #[serde(default)]
    pub rule_id: String,
    /// kind == "forward" 时的素材名称
    #[serde(default)]
    pub alias: String,
    /// kind == "text" 时的直接发送内容
    #[serde(default)]
    pub text: String,
    /// 重复周期：none（一次性）/ daily（每天）/ weekdays（工作日）/ weekly（每周）
    #[serde(default = "default_repeat")]
    pub repeat: String,
    /// 目标群聊 ID；空 = 所有已启用机器人的群
    #[serde(default)]
    pub groups: Vec<String>,
    /// 下次发送时间（Unix 秒）
    #[serde(default)]
    pub run_at: u64,
    #[serde(default)]
    pub created_at: u64,
    /// 是否已完成（仅一次性任务会变为 true；周期任务会推进 run_at）
    #[serde(default)]
    pub done: bool,
    /// 周期任务是否暂停
    #[serde(default)]
    pub paused: bool,
    /// 累计已执行次数
    #[serde(default)]
    pub run_count: u32,
    #[serde(default)]
    pub sent_at: u64,
    /// 发送失败 / 部分失败的原因
    #[serde(default)]
    pub last_error: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ScheduleStore {
    #[serde(default)]
    pub items: Vec<Schedule>,
}

impl ScheduleStore {
    /// 待发送排前面（运行中的按时间升序，暂停的排在待发末尾），已处理的按时间倒序排最后。
    pub fn sorted(&self) -> Vec<Schedule> {
        let mut pending: Vec<Schedule> = self.items.iter().filter(|s| !s.done).cloned().collect();
        let mut done: Vec<Schedule> = self.items.iter().filter(|s| s.done).cloned().collect();
        pending.sort_by(|a, b| a.paused.cmp(&b.paused).then_with(|| a.run_at.cmp(&b.run_at)));
        done.sort_by(|a, b| b.run_at.cmp(&a.run_at));
        pending.extend(done);
        pending
    }

    pub fn add(&mut self, s: Schedule) {
        self.items.push(s);
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|s| s.id != id);
        self.items.len() != before
    }

    pub fn clear_done(&mut self) -> usize {
        let before = self.items.len();
        self.items.retain(|s| !s.done);
        before - self.items.len()
    }

    pub fn toggle_pause(&mut self, id: &str, paused: bool) -> bool {
        if let Some(s) = self.items.iter_mut().find(|s| s.id == id && !s.done) {
            s.paused = paused;
            true
        } else {
            false
        }
    }
}

pub fn load_schedules(path: &Path) -> ScheduleStore {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<ScheduleStore>(&text).unwrap_or_default(),
        Err(_) => ScheduleStore::default(),
    }
}

pub fn save_schedules(path: &Path, store: &ScheduleStore) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("保存定时任务失败：{e}"))
}

pub fn normalize_repeat(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "daily" => "daily".to_string(),
        "weekdays" => "weekdays".to_string(),
        "weekly" => "weekly".to_string(),
        _ => "none".to_string(),
    }
}

/// 北京时间星期几：0=周一 .. 4=周五 .. 6=周日。
fn beijing_weekday(unix_secs: u64) -> u64 {
    let days = (unix_secs + 8 * 3600) / 86400;
    (days + 3) % 7
}

/// 计算周期任务的下一次触发时间；一次性任务返回 None。
pub fn next_run_at(current_run_at: u64, repeat: &str, now: u64) -> Option<u64> {
    let rep = normalize_repeat(repeat);
    if rep == "none" {
        return None;
    }
    let mut next = current_run_at;
    match rep.as_str() {
        "daily" => {
            while next <= now {
                next = next.saturating_add(86400);
            }
        }
        "weekly" => {
            while next <= now {
                next = next.saturating_add(7 * 86400);
            }
        }
        "weekdays" => {
            loop {
                next = next.saturating_add(86400);
                if next > now && beijing_weekday(next) < 5 {
                    break;
                }
            }
        }
        _ => return None,
    }
    Some(next)
}

/// 新建一条定时任务。
pub fn build_schedule(
    kind: &str,
    rule: &str,
    alias: &str,
    text: &str,
    title: &str,
    at: u64,
    repeat: &str,
    groups: &[String],
) -> Result<Schedule, String> {
    if !matches!(kind, "rule" | "forward" | "text") {
        return Err("不支持的定时类型".to_string());
    }
    if kind == "rule" && rule.trim().is_empty() {
        return Err("缺少要定时发送的规则".to_string());
    }
    if kind == "forward" && alias.trim().is_empty() {
        return Err("缺少要定时转发的素材名称".to_string());
    }
    let clean_text = text.trim();
    if kind == "text" && clean_text.is_empty() {
        return Err("请填写要定时发送的消息内容".to_string());
    }
    let now = now_secs();
    if at + 5 < now {
        return Err("定时时间已经过去了，请重新选择日期和时间".to_string());
    }
    let mut seen = std::collections::HashSet::new();
    let groups: Vec<String> = groups
        .iter()
        .map(|g| g.trim().to_string())
        .filter(|g| !g.is_empty() && g.ends_with("@chatroom"))
        .filter(|g| seen.insert(g.clone()))
        .collect();
    let title = title.trim();
    let title = if title.is_empty() {
        if kind == "forward" {
            format!("素材「{alias}」")
        } else if kind == "text" {
            let short: String = clean_text.chars().take(18).collect();
            if clean_text.chars().count() > 18 {
                format!("{short}…")
            } else {
                short
            }
        } else {
            "定时发送".to_string()
        }
    } else {
        title.to_string()
    };
    Ok(Schedule {
        id: new_id(),
        title,
        kind: kind.to_string(),
        rule_id: rule.trim().to_string(),
        alias: alias.trim().to_string(),
        text: clean_text.to_string(),
        repeat: normalize_repeat(repeat),
        groups,
        run_at: at,
        created_at: now,
        done: false,
        paused: false,
        run_count: 0,
        sent_at: 0,
        last_error: String::new(),
    })
}

/// 定时任务循环：机器人启动时一起启动，每 500ms 检查一次到点的任务。
pub async fn run(app: AppHandle, daemon: Daemon, account: String, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let now = now_secs();
        let due: Vec<Schedule> = {
            let state = app.state::<AppState>();
            let store = state.schedules.lock().unwrap();
            store
                .items
                .iter()
                .filter(|s| !s.done && !s.paused && s.run_at <= now)
                .cloned()
                .collect()
        };
        for item in due {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let res = crate::bot::fire_schedule(&app, &daemon, &account, &item).await;
            let (err_text, summary) = match &res {
                Ok(s) => (String::new(), s.clone()),
                Err(e) => (e.clone(), format!("失败：{e}")),
            };
            let saved = {
                let state = app.state::<AppState>();
                let mut store = state.schedules.lock().unwrap();
                let mut next = store.clone();
                let now_done = now_secs();
                if let Some(s) = next.items.iter_mut().find(|s| s.id == item.id) {
                    s.sent_at = now_done;
                    s.last_error = err_text;
                    s.run_count = s.run_count.saturating_add(1);
                    if let Some(next_ts) = next_run_at(s.run_at, &s.repeat, now_done) {
                        s.run_at = next_ts;
                        s.done = false;
                    } else {
                        s.done = true;
                    }
                }
                match save_schedules(&state.schedules_path, &next) {
                    Ok(()) => {
                        *store = next;
                        true
                    }
                    Err(e) => {
                        drop(store);
                        crate::bot::log(&app, format!("保存定时任务状态失败：{e}"));
                        false
                    }
                }
            };
            if saved {
                crate::bot::log(&app, format!("⏰ 定时任务「{}」{}", item.title, summary));
                let _ = app.emit("schedule-updated", json!({}));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_schedule_validates_and_cleans() {
        let now = now_secs();
        assert!(build_schedule("rule", "r1", "", "", "天气", now - 600, "none", &[]).is_err());
        assert!(build_schedule("bogus", "r1", "", "", "x", now + 600, "none", &[]).is_err());
        assert!(build_schedule("rule", "", "", "", "x", now + 600, "none", &[]).is_err());
        assert!(build_schedule("forward", "", " ", "", "x", now + 600, "none", &[]).is_err());
        assert!(build_schedule("text", "", "", "  ", "", now + 600, "daily", &[]).is_err());

        let gs = vec![
            " a@chatroom ".to_string(),
            "a@chatroom".to_string(),
            "b@chatroom".to_string(),
            "bad-id".to_string(),
            "".to_string(),
        ];
        let s = build_schedule("rule", "r1", "资料", "", "  固定回复「天气」 ", now + 600, "daily", &gs).unwrap();
        assert_eq!(s.groups, vec!["a@chatroom".to_string(), "b@chatroom".to_string()]);
        assert_eq!(s.title, "固定回复「天气」");
        assert_eq!(s.repeat, "daily");
        assert!(!s.done);

        let t = build_schedule("text", "", "", "早安大家！", "", now + 600, "weekdays", &[]).unwrap();
        assert_eq!(t.title, "早安大家！");
        assert_eq!(t.repeat, "weekdays");
    }

    #[test]
    fn next_run_at_handles_repeats() {
        assert_eq!(next_run_at(1_000_000, "none", 1_000_005), None);
        assert_eq!(next_run_at(1_000_000, "daily", 1_000_005), Some(1_086_400));
        assert_eq!(next_run_at(1_000_000, "weekly", 1_000_005), Some(1_604_800));
        // 2026-12-25 01:00 UTC (09:00 BJT, Friday) = 1798160400 -> next weekday is Monday 2026-12-28
        let fri_9am_bjt = 1798160400u64;
        assert_eq!(beijing_weekday(fri_9am_bjt), 4);
        let mon_9am_bjt = next_run_at(fri_9am_bjt, "weekdays", fri_9am_bjt + 10).unwrap();
        assert_eq!(beijing_weekday(mon_9am_bjt), 0);
        assert_eq!(mon_9am_bjt - fri_9am_bjt, 3 * 86400);
    }

    #[test]
    fn store_sort_and_remove() {
        let now = now_secs();
        let mut store = ScheduleStore::default();
        let mut a = build_schedule("rule", "r1", "", "", "A", now + 300, "none", &[]).unwrap();
        a.id = "a".to_string();
        let mut b = build_schedule("rule", "r2", "", "", "B", now + 100, "none", &[]).unwrap();
        b.id = "b".to_string();
        let mut c = build_schedule("rule", "r3", "", "", "C", now + 200, "none", &[]).unwrap();
        c.id = "c".to_string();
        c.done = true;
        store.add(a);
        store.add(b);
        store.add(c);
        let list = store.sorted();
        assert_eq!(list[0].id, "b");
        assert_eq!(list[1].id, "a");
        assert_eq!(list[2].id, "c");
        assert_eq!(store.clear_done(), 1);
        assert!(store.remove("a"));
        assert!(!store.remove("nope"));
        assert_eq!(store.items.len(), 1);
    }
}
