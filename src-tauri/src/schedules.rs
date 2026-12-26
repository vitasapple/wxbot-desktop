//! 定时发送：给任意一条已保存的回复（内置任务 / 固定回复 / 接口回复 / 素材合并转发）
//! 设置一个日期 + 时间，到点由机器人在指定群（默认所有已启用的群）自动发送。
//! 一次性任务，数据保存在 schedules.json。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::daemon::Daemon;
use crate::AppState;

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
    /// 展示用的标题，例如「固定回复「天气」」
    #[serde(default)]
    pub title: String,
    /// 发送类型：rule = 按某条回复规则发送；forward = 直接转发已保存的素材
    #[serde(default)]
    pub kind: String,
    /// kind == "rule" 时对应的规则 id
    #[serde(default)]
    pub rule_id: String,
    /// kind == "forward" 时的素材名称
    #[serde(default)]
    pub alias: String,
    /// 目标群聊 ID；空 = 所有已启用机器人的群
    #[serde(default)]
    pub groups: Vec<String>,
    /// 发送时间（Unix 秒，前端按本地日期时间换算）
    #[serde(default)]
    pub run_at: u64,
    #[serde(default)]
    pub created_at: u64,
    /// 一次性任务：是否已经处理过（成功或失败都算处理完）
    #[serde(default)]
    pub done: bool,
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
    /// 待发送的按时间从近到远排前面，已处理的按时间倒序排后面。
    pub fn sorted(&self) -> Vec<Schedule> {
        let mut pending: Vec<Schedule> = self.items.iter().filter(|s| !s.done).cloned().collect();
        let mut done: Vec<Schedule> = self.items.iter().filter(|s| s.done).cloned().collect();
        pending.sort_by(|a, b| a.run_at.cmp(&b.run_at));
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

/// 新建一条定时任务（由 Tauri 命令调用；规则 / 素材是否存在由命令层校验）。
pub fn build_schedule(
    kind: &str,
    rule: &str,
    alias: &str,
    title: &str,
    at: u64,
    groups: &[String],
) -> Result<Schedule, String> {
    if kind != "rule" && kind != "forward" {
        return Err("不支持的定时类型".to_string());
    }
    if kind == "rule" && rule.trim().is_empty() {
        return Err("缺少要定时发送的规则".to_string());
    }
    if kind == "forward" && alias.trim().is_empty() {
        return Err("缺少要定时转发的素材名称".to_string());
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
        groups,
        run_at: at,
        created_at: now,
        done: false,
        sent_at: 0,
        last_error: String::new(),
    })
}

/// 定时任务循环：机器人启动时一起启动，每 500ms 检查一次到点的任务。
pub async fn run(app: AppHandle, daemon: Daemon, account: String, stop: Arc<AtomicBool>) {
    // 启动时先把「运行期间到点」的待办捞出来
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
                .filter(|s| !s.done && s.run_at <= now)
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
                if let Some(s) = next.items.iter_mut().find(|s| s.id == item.id) {
                    s.done = true;
                    s.sent_at = now_secs();
                    s.last_error = err_text;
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
        // 过去的时间要报错
        assert!(build_schedule("rule", "r1", "", "天气", now - 600, &[]).is_err());
        // 类型 / 必填校验
        assert!(build_schedule("bogus", "r1", "", "x", now + 600, &[]).is_err());
        assert!(build_schedule("rule", "", "", "x", now + 600, &[]).is_err());
        assert!(build_schedule("forward", "", " ", "x", now + 600, &[]).is_err());
        // 群 ID 清理 + 去重
        let gs = vec![
            " a@chatroom ".to_string(),
            "a@chatroom".to_string(),
            "b@chatroom".to_string(),
            "bad-id".to_string(),
            "".to_string(),
        ];
        let s = build_schedule("rule", "r1", "资料", "  固定回复「天气」 ", now + 600, &gs).unwrap();
        assert_eq!(s.groups, vec!["a@chatroom".to_string(), "b@chatroom".to_string()]);
        assert_eq!(s.title, "固定回复「天气」");
        assert_eq!(s.kind, "rule");
        assert!(!s.done);
        assert!(s.id.starts_with("sched-"));
        // 没填标题时按类型生成默认标题
        let f = build_schedule("forward", "", "资料", "", now + 600, &[]).unwrap();
        assert_eq!(f.title, "素材「资料」");
    }

    #[test]
    fn store_sort_and_remove() {
        let now = now_secs();
        let mut store = ScheduleStore::default();
        let mut a = build_schedule("rule", "r1", "", "A", now + 300, &[]).unwrap();
        a.id = "a".to_string();
        let mut b = build_schedule("rule", "r2", "", "B", now + 100, &[]).unwrap();
        b.id = "b".to_string();
        let mut c = build_schedule("rule", "r3", "", "C", now + 200, &[]).unwrap();
        c.id = "c".to_string();
        c.done = true;
        store.add(a);
        store.add(b);
        store.add(c);
        let list = store.sorted();
        assert_eq!(list[0].id, "b");
        assert_eq!(list[1].id, "a");
        assert_eq!(list[2].id, "c");
        assert!(store.remove("a"));
        assert!(!store.remove("nope"));
        assert_eq!(store.items.len(), 2);
    }
}