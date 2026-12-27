//! 内置关键词任务表：随应用一起发布的默认任务，首次启动自动启用，
//! 机器人一开就会自动回复表里的所有关键词。用户可在「任务表」页开关、重置。

use crate::rules::{ApiConfig, CardReply, ForwardReply, LinkReply, MediaReply, Rule};

pub const BUILTIN_PREFIX: &str = "builtin-";

fn task(
    id: &str,
    title: &str,
    keywords: &[&str],
    reply_type: &str,
    reply: &str,
) -> Rule {
    Rule {
        id: format!("{BUILTIN_PREFIX}{id}"),
        enabled: true,
        action: "static".to_string(),
        match_mode: "contains".to_string(),
        keywords: keywords.iter().map(|k| k.to_string()).collect(),
        groups: Vec::new(),
        reply_type: reply_type.to_string(),
        reply: reply.to_string(),
        media: MediaReply::default(),
        link: LinkReply::default(),
        card: CardReply::default(),
        forward: ForwardReply::default(),
        api: ApiConfig::default(),
        builtin: true,
        title: title.to_string(),
        cooldown_secs: 0,
        reply_chance: 100,
    }
}

/// 内置任务表（所有任务默认开启，自动回复）。
pub fn builtin_rules() -> Vec<Rule> {
    let mut list = Vec::new();

    list.push(task(
        "help",
        "帮助菜单",
        &["帮助", "菜单"],
        "text",
        "🐾 wxbot 关键词任务表\n发送以下关键词会自动回复：\n• 功能 → 查看已开启的内置玩法（天气、签到、运势、夸夸…）\n• 群规 → 群规说明\n• 官网 → 项目链接\n• 名片 → 我的微信名片\n• 你好 → 打招呼\n更多关键词和玩法可由管理员在面板里添加、开关～",
    ));

    list.push(task(
        "rules",
        "群规",
        &["群规"],
        "text",
        "📌 群规\n1. 友善交流，不要人身攻击\n2. 禁止广告、刷屏和无关链接\n3. 有问题请 @管理员",
    ));

    list.push(task(
        "hello",
        "打招呼",
        &["你好", "hello"],
        "text",
        "你好呀～我是群里的自动回复小助手，发送「帮助」看看我能做什么 🐾",
    ));

    let mut site = task(
        "site",
        "官网链接",
        &["官网", "项目地址"],
        "link",
        "",
    );
    site.link = LinkReply {
        url: "https://github.com/vitasapple/wxbot-desktop".to_string(),
        title: "wxbot · 微信群关键词回复工具".to_string(),
        description: "Tauri + Rust 写的 Windows 微信群机器人：固定回复、接口回复，文本 / 图片（可多条）/ 链接 / 名片都能发".to_string(),
        thumbnail_url: String::new(),
    };
    list.push(site);

    let mut card = task("card", "我的名片", &["名片"], "card", "");
    card.card = CardReply {
        contact_id: "self".to_string(),
    };
    list.push(card);

    list
}

/// 把内置任务合并进已保存的规则列表：
/// - 内置任务的文案以代码为准（跟随版本更新），但保留用户设置的开关状态；
/// - 缺失的内置任务补到最前面；
/// - 用户自己添加的规则原样保留在后面。
/// 返回 (合并后的列表, 是否有变化)。
pub fn merge_builtin(existing: Vec<Rule>) -> (Vec<Rule>, bool) {
    let builtins = builtin_rules();
    let mut out: Vec<Rule> = Vec::with_capacity(existing.len() + builtins.len());
    let mut changed = false;

    for b in &builtins {
        let mut rule = b.clone();
        if let Some(cur) = existing.iter().find(|r| r.id == b.id) {
            rule.enabled = cur.enabled;
            let same = serde_json::to_string(cur).ok() == serde_json::to_string(&rule).ok();
            if !same {
                changed = true;
            }
        } else {
            changed = true;
        }
        out.push(rule);
    }

    for r in existing {
        if r.builtin || r.id.starts_with(BUILTIN_PREFIX) {
            continue;
        }
        out.push(r);
    }

    (out, changed)
}

/// 恢复内置任务表：丢弃对内置任务的改动，全部重新启用，用户规则保留。
pub fn reset_builtin(existing: Vec<Rule>) -> Vec<Rule> {
    let mut out = builtin_rules();
    for r in existing {
        if r.builtin || r.id.starts_with(BUILTIN_PREFIX) {
            continue;
        }
        out.push(r);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Rule;

    #[test]
    fn builtins_are_valid_and_enabled() {
        for (i, r) in builtin_rules().into_iter().enumerate() {
            assert!(r.enabled);
            assert!(r.builtin);
            assert!(r.id.starts_with(BUILTIN_PREFIX));
            let id = r.id.clone();
            assert!(r.normalized(i).is_ok(), "内置任务 {} 校验失败", id);
        }
    }

    #[test]
    fn merge_keeps_user_toggle_and_user_rules() {
        let mut existing = builtin_rules();
        existing[0].enabled = false;
        let user = Rule {
            id: "r-user".to_string(),
            enabled: true,
            action: "static".to_string(),
            match_mode: "contains".to_string(),
            keywords: vec!["自定义".to_string()],
            groups: Vec::new(),
            reply_type: "text".to_string(),
            reply: "ok".to_string(),
            media: MediaReply::default(),
            link: LinkReply::default(),
            card: CardReply::default(),
            forward: ForwardReply::default(),
            api: ApiConfig::default(),
            builtin: false,
            title: String::new(),
            cooldown_secs: 0,
            reply_chance: 100,
        };
        existing.push(user);
        let (merged, changed) = merge_builtin(existing);
        assert!(!changed);
        assert!(!merged[0].enabled);
        assert_eq!(merged.iter().filter(|r| r.builtin).count(), builtin_rules().len());
        assert!(merged.iter().any(|r| r.id == "r-user"));
    }

    #[test]
    fn merge_adds_missing_builtins() {
        let (merged, changed) = merge_builtin(Vec::new());
        assert!(changed);
        assert_eq!(merged.len(), builtin_rules().len());
    }

    #[test]
    fn weather_sample_removed_and_help_mentions_features() {
        let rules = builtin_rules();
        assert!(!rules.iter().any(|r| r.id == "builtin-weather"));
        let help = rules.iter().find(|r| r.id == "builtin-help").unwrap();
        assert!(help.reply.contains("功能"));
    }

    #[test]
    fn reset_reenables_all() {
        let mut existing = builtin_rules();
        existing[1].enabled = false;
        let after = reset_builtin(existing);
        assert!(after.iter().all(|r| r.enabled));
    }
}