//! 群聊管理：从本地 daemon 读出微信号加入的所有群聊，并记住每个群是否启用机器人。
//! 只有打开开关的群，机器人才会按规则 / 内置玩法回复（groups.json）。

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::daemon::{enc, Daemon};

fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 一个群的机器人开关。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct GroupSetting {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// 是否在这个群启用机器人（默认关闭，需要在面板「群聊」页手动打开）
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct GroupStore {
    #[serde(default)]
    pub items: Vec<GroupSetting>,
}

impl GroupStore {
    pub fn is_enabled(&self, id: &str) -> bool {
        self.items.iter().any(|g| g.id == id && g.enabled)
    }

    pub fn set_enabled(&mut self, id: &str, name: &str, enabled: bool) -> bool {
        if let Some(g) = self.items.iter_mut().find(|g| g.id == id) {
            let name_empty = g.name.trim().is_empty();
            let name = name.trim();
            let changed = g.enabled != enabled || (name_empty && !name.is_empty());
            g.enabled = enabled;
            if name_empty && !name.is_empty() {
                g.name = name.to_string();
            }
            if changed {
                g.updated_at = now_secs();
            }
            changed
        } else {
            self.items.push(GroupSetting {
                id: id.to_string(),
                name: name.trim().to_string(),
                enabled,
                updated_at: now_secs(),
            });
            true
        }
    }

    pub fn set_all(&mut self, enabled: bool) -> bool {
        let now = now_secs();
        let mut changed = false;
        for g in &mut self.items {
            if g.enabled != enabled {
                g.enabled = enabled;
                g.updated_at = now;
                changed = true;
            }
        }
        changed
    }

    /// 用 daemon 最新拉到的群列表覆盖（保留已有开关状态，新群默认关闭）。
    /// 返回是否有变化。
    pub fn merge_fetched(&mut self, fetched: &[(String, String)]) -> bool {
        let mut next: Vec<GroupSetting> = Vec::with_capacity(fetched.len());
        for (id, name) in fetched {
            let prev = self.items.iter().find(|g| &g.id == id);
            let name = if name.trim().is_empty() {
                prev.map(|p| p.name.clone()).unwrap_or_else(|| id.clone())
            } else {
                name.trim().to_string()
            };
            next.push(GroupSetting {
                id: id.clone(),
                name,
                enabled: prev.map(|p| p.enabled).unwrap_or(false),
                updated_at: prev.map(|p| p.updated_at).unwrap_or(0),
            });
        }
        let before = serde_json::to_string(&self.items).unwrap_or_default();
        let after = serde_json::to_string(&next).unwrap_or_default();
        if before != after {
            self.items = next;
            true
        } else {
            false
        }
    }

    pub fn name_of(&self, id: &str) -> String {
        self.items
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| id.to_string())
    }

    /// 已启用的群排在前面，其余按群名排序。
    pub fn sorted(&self) -> Vec<GroupSetting> {
        let mut list = self.items.clone();
        list.sort_by(|a, b| b.enabled.cmp(&a.enabled).then_with(|| a.name.cmp(&b.name)));
        list
    }
}

pub fn load_groups(path: &Path) -> GroupStore {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<GroupStore>(&text).unwrap_or_default(),
        Err(_) => GroupStore::default(),
    }
}

pub fn save_groups(path: &Path, store: &GroupStore) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("保存群聊设置失败：{e}"))
}

/// 让 daemon 先从微信同步一次群目录（失败不影响），再读出所有已保存的群。
pub async fn sync_groups(daemon: &Daemon, account: &str) -> Result<Vec<(String, String)>, String> {
    let idem = format!("wxbot-groupsync-{}", unix_millis());
    if let Ok(op) = daemon
        .post_json(
            &format!("/v1/accounts/{}/group-sync", enc(account)),
            &serde_json::json!({}),
            Some(idem.as_str()),
        )
        .await
    {
        if let Some(op_id) = op.get("id").and_then(|v| v.as_str()) {
            if !op_id.is_empty() {
                let path = format!(
                    "/v1/accounts/{}/account-operations/{}",
                    enc(account),
                    enc(op_id)
                );
                for _ in 0..20 {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    match daemon.get_json(&path).await {
                        Ok(v) => {
                            let st = v.get("state").and_then(|x| x.as_str()).unwrap_or("");
                            if matches!(st, "succeeded" | "failed" | "cancelled") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
        }
    }
    fetch_groups(daemon, account).await
}

/// 读取已保存的群列表（`GET /groups`，翻页取全；拿不到时退回 `/threads?kind=group`）。
pub async fn fetch_groups(daemon: &Daemon, account: &str) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..30 {
        let mut path = format!("/v1/accounts/{}/groups?limit=200", enc(account));
        if let Some(c) = &cursor {
            path.push_str("&cursor=");
            path.push_str(&enc(c));
        }
        let page: Value = daemon.get_json(&path).await?;
        if let Some(items) = page.get("items").and_then(|v| v.as_array()) {
            for item in items {
                if item.get("deleted").and_then(|v| v.as_bool()) == Some(true) {
                    continue;
                }
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if id.is_empty() || !id.ends_with("@chatroom") {
                    continue;
                }
                if item.get("isInGroup").and_then(|v| v.as_bool()) == Some(false) {
                    continue;
                }
                let name = ["displayName", "remark", "name"]
                    .iter()
                    .find_map(|k| {
                        item.get(*k)
                            .and_then(|v| v.as_str())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                    })
                    .unwrap_or_else(|| id.clone());
                if !out.iter().any(|(gid, _)| gid == &id) {
                    out.push((id, name));
                }
            }
        }
        cursor = page
            .get("nextCursor")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        if cursor.is_none() {
            break;
        }
    }
    if out.is_empty() {
        // 兜底：从会话列表里挑 kind=group 的群
        if let Ok(page) = daemon
            .get_json(&format!(
                "/v1/accounts/{}/threads?kind=group&limit=200",
                enc(account)
            ))
            .await
        {
            if let Some(items) = page.get("items").and_then(|v| v.as_array()) {
                for item in items {
                    let id = item
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if !id.ends_with("@chatroom") {
                        continue;
                    }
                    let name = item
                        .get("displayName")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| id.clone());
                    if !out.iter().any(|(gid, _)| gid == &id) {
                        out.push((id, name));
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_check_enabled() {
        let mut store = GroupStore::default();
        assert!(!store.is_enabled("a@chatroom"));
        store.set_enabled("a@chatroom", "测试群", true);
        assert!(store.is_enabled("a@chatroom"));
        assert!(!store.is_enabled("b@chatroom"));
        store.set_enabled("a@chatroom", "", false);
        assert!(!store.is_enabled("a@chatroom"));
        assert_eq!(store.name_of("a@chatroom"), "测试群");
    }

    #[test]
    fn merge_keeps_old_switch_and_defaults_new_to_off() {
        let mut store = GroupStore::default();
        store.set_enabled("a@chatroom", "A 群", true);
        store.set_enabled("old@chatroom", "已退的群", true);
        let fetched = vec![
            ("a@chatroom".to_string(), "A 群改名".to_string()),
            ("b@chatroom".to_string(), "B 群".to_string()),
        ];
        assert!(store.merge_fetched(&fetched));
        assert_eq!(store.items.len(), 2);
        assert!(store.is_enabled("a@chatroom"));
        assert!(!store.is_enabled("b@chatroom"));
        assert_eq!(store.name_of("a@chatroom"), "A 群改名");
        // 同样的列表再合并一次：没有变化
        assert!(!store.merge_fetched(&fetched));
    }

    #[test]
    fn sorted_puts_enabled_first() {
        let mut store = GroupStore::default();
        store.set_enabled("b@chatroom", "B 群", false);
        store.set_enabled("a@chatroom", "A 群", true);
        let list = store.sorted();
        assert_eq!(list[0].id, "a@chatroom");
        assert!(list[0].enabled);
    }
}