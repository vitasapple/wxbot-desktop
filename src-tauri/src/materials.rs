//! 聊天记录素材（合并转发 / 折叠消息）。
//!
//! 用法：私聊机器人，**引用**一张聊天记录卡片并发送 `存%名称`，机器人记住「名称 → 这张卡片」；
//! 群里命中规则关键词时，把保存的卡片原样转发出去。发送 `删%名称` 或在软件里点删除即可移除。
//! 数据保存在数据目录的 materials.json。

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// 一张保存下来的聊天记录卡片。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Material {
    /// 别名（私聊发送 `存%名称` 里的名称；规则里引用同一个名称）
    pub alias: String,
    /// daemon 本地消息 ID（被引用的那张聊天记录卡片）
    pub message_id: String,
    /// 卡片标题（微信给的标题；没有就用消息摘要）
    #[serde(default)]
    pub title: String,
    /// 卡片里有多少条子消息
    #[serde(default)]
    pub count: u32,
    /// 内容预览（前几条的文字摘要）
    #[serde(default)]
    pub preview: String,
    /// 保存时间（Unix 秒）
    #[serde(default)]
    pub saved_at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MaterialStore {
    /// 管理员 wxid：第一个成功保存素材的人；之后只有他私聊发的 存% / 删% 才生效
    #[serde(default)]
    pub admin: String,
    #[serde(default)]
    pub items: Vec<Material>,
}

impl MaterialStore {
    /// 按别名找素材（先精确匹配，再忽略英文大小写）。
    pub fn find(&self, alias: &str) -> Option<&Material> {
        let a = alias.trim();
        if a.is_empty() {
            return None;
        }
        self.items
            .iter()
            .find(|m| m.alias == a)
            .or_else(|| self.items.iter().find(|m| m.alias.eq_ignore_ascii_case(a)))
    }

    /// 按别名删除，返回是否删掉了。
    pub fn remove(&mut self, alias: &str) -> bool {
        let a = alias.trim();
        let before = self.items.len();
        self.items
            .retain(|m| m.alias != a && !m.alias.eq_ignore_ascii_case(a));
        self.items.len() != before
    }

    /// 新增或覆盖同名的素材。
    pub fn upsert(&mut self, material: Material) {
        if let Some(existing) = self
            .items
            .iter_mut()
            .find(|m| m.alias == material.alias)
        {
            *existing = material;
        } else {
            self.items.push(material);
        }
    }

    /// 按保存时间从新到旧排序的一份拷贝。
    pub fn sorted(&self) -> Vec<Material> {
        let mut items = self.items.clone();
        items.sort_by(|a, b| b.saved_at.cmp(&a.saved_at));
        items
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn load_materials(path: &Path) -> MaterialStore {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<MaterialStore>(&text).unwrap_or_default(),
        Err(_) => MaterialStore::default(),
    }
}

pub fn write_materials(path: &Path, store: &MaterialStore) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("保存素材失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(alias: &str, id: &str) -> Material {
        Material {
            alias: alias.to_string(),
            message_id: id.to_string(),
            title: "群聊的聊天记录".to_string(),
            count: 3,
            preview: "第一条 / 第二条".to_string(),
            saved_at: 1,
        }
    }

    #[test]
    fn upsert_find_remove() {
        let mut store = MaterialStore::default();
        store.upsert(sample("资料", "m1"));
        store.upsert(sample("教程", "m2"));
        assert_eq!(store.find("资料").map(|m| m.message_id.as_str()), Some("m1"));
        // 同名覆盖
        store.upsert(sample("资料", "m9"));
        assert_eq!(store.find("资料").map(|m| m.message_id.as_str()), Some("m9"));
        assert_eq!(store.items.len(), 2);
        // 删除
        assert!(store.remove("教程"));
        assert!(!store.remove("教程"));
        assert!(store.find("教程").is_none());
    }
}