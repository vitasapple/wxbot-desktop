//! wxbot 桌面客户端后端（Tauri v2）。
//! 负责：拉起/探测本地 agent-wechat daemon、扫码登录流程、规则持久化、机器人开关与日志。

mod ai;
mod bot;
mod builtin;
mod daemon;
mod features;
mod groups;
mod materials;
mod rules;
mod schedules;
mod settings;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, State};

use crate::daemon::{AccountInfo, Daemon};
use crate::features::{CheckinStore, FeatureInfo, FeatureStore};
use crate::groups::{GroupSetting, GroupStore};
use crate::materials::{load_materials, write_materials, Material, MaterialStore};
use crate::schedules::{Schedule, ScheduleStore};
use crate::rules::{load_rules as load_rules_file, save_rules as write_rules_file, Rule};
use crate::settings::{load_settings, save_settings as write_settings_file, Settings};

#[derive(Clone)]
pub struct LoginSession {
    pub account_id: String,
    pub op_id: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LogItem {
    pub time: String,
    pub text: String,
}

#[derive(Default)]
pub struct BotControl {
    pub running: bool,
    pub stop: Option<Arc<AtomicBool>>,
    pub handled: u64,
    pub account_id: String,
    pub last_error: String,
    pub own_names: Vec<String>,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct BotStatus {
    pub running: bool,
    pub handled: u64,
    pub account_id: String,
    pub last_error: String,
}

impl BotControl {
    fn to_status(&self) -> BotStatus {
        BotStatus {
            running: self.running,
            handled: self.handled,
            account_id: self.account_id.clone(),
            last_error: self.last_error.clone(),
        }
    }
}

pub struct AppState {
    pub daemon: Daemon,
    pub rules: Mutex<Vec<Rule>>,
    pub rules_path: PathBuf,
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    pub materials: Mutex<MaterialStore>,
    pub materials_path: PathBuf,
    pub groups: Mutex<GroupStore>,
    pub groups_path: PathBuf,
    pub features: Mutex<FeatureStore>,
    pub features_path: PathBuf,
    pub checkins: Mutex<CheckinStore>,
    pub checkins_path: PathBuf,
    pub names: Mutex<HashMap<String, String>>,
    pub schedules: Mutex<ScheduleStore>,
    pub schedules_path: PathBuf,
    pub login: Mutex<Option<LoginSession>>,
    pub bot: Mutex<BotControl>,
    pub logs: Mutex<VecDeque<LogItem>>,
    pub last_reply: Mutex<HashMap<String, Instant>>,
    pub rule_cooldowns: Mutex<HashMap<String, Instant>>,
    pub ai_history: Mutex<ai::AiHistoryStore>,
    pub boot_guard: tokio::sync::Mutex<()>,
}

impl AppState {
    fn new(app: &AppHandle) -> Self {
        let dir = app.path().app_data_dir().unwrap_or_else(|_| PathBuf::from("."));
        let _ = std::fs::create_dir_all(&dir);
        let rules_path = dir.join("rules.json");
        let settings_path = dir.join("settings.json");
        let materials_path = dir.join("materials.json");
        let groups_path = dir.join("groups.json");
        let features_path = dir.join("features.json");
        let checkins_path = dir.join("checkins.json");
        let schedules_path = dir.join("schedules.json");
        let settings = load_settings(&settings_path);
        let materials = load_materials(&materials_path);
        let groups = groups::load_groups(&groups_path);
        let features = features::load_features(&features_path);
        let checkins = features::load_checkins(&checkins_path);
        let schedules = schedules::load_schedules(&schedules_path);
        // 读取已保存的规则，并把「内置关键词任务表」合并进来（缺失的补上、文案跟随版本更新、保留用户开关）
        let saved = if rules_path.exists() {
            load_rules_file(&rules_path)
        } else {
            Vec::new()
        };
        let (rules, changed) = builtin::merge_builtin(saved);
        if changed || !rules_path.exists() {
            let _ = write_rules_file(&rules_path, &rules);
        }
        Self {
            daemon: Daemon::new(),
            rules: Mutex::new(rules),
            rules_path,
            settings: Mutex::new(settings),
            settings_path,
            materials: Mutex::new(materials),
            materials_path,
            groups: Mutex::new(groups),
            groups_path,
            features: Mutex::new(features),
            features_path,
            checkins: Mutex::new(checkins),
            checkins_path,
            names: Mutex::new(HashMap::new()),
            schedules: Mutex::new(schedules),
            schedules_path,
            login: Mutex::new(None),
            bot: Mutex::new(BotControl::default()),
            logs: Mutex::new(VecDeque::new()),
            last_reply: Mutex::new(HashMap::new()),
            rule_cooldowns: Mutex::new(HashMap::new()),
            ai_history: Mutex::new(HashMap::new()),
            boot_guard: tokio::sync::Mutex::new(()),
        }
    }

    pub fn push_log(&self, text: impl Into<String>) {
        let mut logs = self.logs.lock().unwrap();
        logs.push_back(LogItem {
            time: now_hms(),
            text: text.into(),
        });
        while logs.len() > 300 {
            logs.pop_front();
        }
    }
}

fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 固定按北京时间（UTC+8）显示 HH:MM:SS。
fn now_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let local = (secs + 8 * 3600) % 86400;
    format!("{:02}:{:02}:{:02}", local / 3600, (local % 3600) / 60, local % 60)
}

// ---------------------------------------------------------------------------
// daemon 进程管理
// ---------------------------------------------------------------------------

/// 找到 wx.exe：打包后位于主程序同目录；开发模式在 src-tauri/binaries 下；最后兜底查 PATH。
fn locate_wx_exe() -> Option<PathBuf> {
    let triple = "x86_64-pc-windows-msvc";
    let sidecar_name = format!("wx-{triple}.exe");
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("wx.exe");
            if candidate.exists() {
                return Some(candidate);
            }
            // Tauri 打包 sidecar 时可能保留目标三元组后缀（wx-x86_64-pc-windows-msvc.exe），
            // 这里直接扫描同目录下所有 wx*.exe（排除主程序 wxbot.exe）。
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if name.starts_with("wx") && name.ends_with(".exe") && !name.starts_with("wxbot") {
                        return Some(path);
                    }
                }
            }
            let candidate = dir.join("binaries").join(&sidecar_name);
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries").join(&sidecar_name);
    if dev.exists() {
        return Some(dev);
    }
    if let Ok(paths) = std::env::var("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join("wx.exe");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 后台启动 `wx.exe serve`（不弹黑框、不随客户端退出而结束）。
fn spawn_daemon() -> Result<(), String> {
    let exe = locate_wx_exe().ok_or_else(|| "找不到内置的 wx.exe（agent-wechat daemon）".to_string())?;
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("serve");
    if let Some(dir) = exe.parent() {
        let _ = cmd.current_dir(dir);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS(0x8) | CREATE_NO_WINDOW(0x08000000)
        cmd.creation_flags(0x8 | 0x0800_0000);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("启动 wx.exe 失败：{e}"))
}

/// 确保 daemon 在线：先探活，不在线就拉起并等它 /health 通过。
async fn ensure_daemon(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if state.daemon.health().await {
        return Ok(());
    }
    let _guard = state.boot_guard.lock().await;
    if state.daemon.health().await {
        return Ok(());
    }
    spawn_daemon()?;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(300)).await;
        if state.daemon.health().await {
            return Ok(());
        }
    }
    Err("wx 后台服务启动超时，请稍后重试".to_string())
}

// ---------------------------------------------------------------------------
// 总览
// ---------------------------------------------------------------------------

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub daemon_running: bool,
    pub authenticated: bool,
    pub account_id: String,
    pub account_alias: String,
    pub own_username: String,
    pub bot_running: bool,
    pub bot_handled: u64,
    pub rule_count: usize,
    pub message: String,
}

#[tauri::command]
async fn get_overview(app: AppHandle) -> Result<Overview, String> {
    let state = app.state::<AppState>();
    let mut ov = Overview::default();
    {
        ov.rule_count = state.rules.lock().unwrap().len();
        let bot = state.bot.lock().unwrap();
        ov.bot_running = bot.running;
        ov.bot_handled = bot.handled;
    }
    if let Err(e) = ensure_daemon(&app).await {
        ov.message = e;
        return Ok(ov);
    }
    ov.daemon_running = true;
    match state.daemon.list_accounts().await {
        Ok(accounts) => {
            if let Some(a) = accounts.iter().find(|a| a.authenticated).or_else(|| accounts.first()) {
                ov.account_id = a.id.clone();
                ov.account_alias = a.alias.clone().unwrap_or_default();
                ov.own_username = a.own_username.clone().unwrap_or_default();
                ov.authenticated = a.authenticated;
            }
        }
        Err(e) => {
            ov.message = e;
        }
    }
    Ok(ov)
}

// ---------------------------------------------------------------------------
// 扫码登录
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct LoginView {
    pub authenticated: bool,
    pub state: String,
    pub qr_generation: i64,
    pub qr_data_url: Option<String>,
    pub message: String,
}

async fn get_op(daemon: &Daemon, account: &str, op: &str) -> Result<Value, String> {
    daemon
        .get_json(&format!(
            "/v1/accounts/{}/account-operations/{}",
            daemon::enc(account),
            daemon::enc(op)
        ))
        .await
}

async fn is_account_authenticated(daemon: &Daemon, account: &str) -> bool {
    match daemon.list_accounts().await {
        Ok(list) => list
            .iter()
            .find(|a| a.id == account)
            .map(|a| a.authenticated)
            .unwrap_or(false),
        Err(_) => false,
    }
}

async fn find_or_create_account(daemon: &Daemon) -> Result<AccountInfo, String> {
    let accounts = daemon.list_accounts().await?;
    if let Some(a) = accounts.first() {
        return Ok(a.clone());
    }
    let created = daemon.post_json("/v1/accounts", &json!({ "alias": "me" }), None).await?;
    let id = created.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let accounts = daemon.list_accounts().await?;
    if let Some(a) = accounts.iter().find(|a| a.id == id) {
        return Ok(a.clone());
    }
    accounts.into_iter().next().ok_or_else(|| "创建账号失败".to_string())
}

async fn qr_data_url(daemon: &Daemon, account: &str, op: &str) -> Result<String, String> {
    let path = format!(
        "/v1/accounts/{}/account-operations/{}/qr",
        daemon::enc(account),
        daemon::enc(op)
    );
    let (_content_type, bytes) = daemon.get_bytes(&path).await?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    ))
}

/// 查询当前登录操作的进度（不下载二维码图片，前端发现代次变化再调用 fetch_qr）。
async fn poll_login_inner(state: &AppState) -> Result<LoginView, String> {
    let session = state.login.lock().unwrap().clone();
    let Some(session) = session else {
        return Ok(LoginView {
            state: "idle".to_string(),
            message: "尚未开始登录".to_string(),
            ..Default::default()
        });
    };
    let op = get_op(&state.daemon, &session.account_id, &session.op_id).await?;
    let op_state = op.get("state").and_then(|v| v.as_str()).unwrap_or("unknown").to_string();
    let qr_generation = op.pointer("/result/qrGeneration").and_then(|v| v.as_i64()).unwrap_or(0);

    if op_state == "succeeded" || op_state == "awaiting_approval" || op_state == "awaiting_scan" {
        let mut ok = is_account_authenticated(&state.daemon, &session.account_id).await;
        if !ok && op_state == "succeeded" {
            // 操作成功到账号状态刷新之间可能有短暂延迟，最多等 2 秒
            for _ in 0..6 {
                tokio::time::sleep(Duration::from_millis(300)).await;
                ok = is_account_authenticated(&state.daemon, &session.account_id).await;
                if ok {
                    break;
                }
            }
        }
        if ok {
            *state.login.lock().unwrap() = None;
            return Ok(LoginView {
                authenticated: true,
                state: "authenticated".to_string(),
                message: "登录成功".to_string(),
                ..Default::default()
            });
        }
    }

    let message = match op_state.as_str() {
        "failed" => {
            let detail = op
                .pointer("/result/message")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if detail.is_empty() {
                "登录失败，请重新获取二维码".to_string()
            } else {
                format!("登录失败：{detail}")
            }
        }
        "expired" => "二维码已过期，请重新获取".to_string(),
        "cancelled" => "登录已取消，请重新获取二维码".to_string(),
        _ => String::new(),
    };
    if matches!(op_state.as_str(), "failed" | "expired" | "cancelled") {
        *state.login.lock().unwrap() = None;
    }
    Ok(LoginView {
        authenticated: false,
        state: op_state,
        qr_generation,
        qr_data_url: None,
        message,
    })
}

#[tauri::command]
async fn start_login(app: AppHandle) -> Result<LoginView, String> {
    let state = app.state::<AppState>();
    ensure_daemon(&app).await?;
    let daemon = state.daemon.clone();
    let account = find_or_create_account(&daemon).await?;
    if account.authenticated {
        *state.login.lock().unwrap() = None;
        return Ok(LoginView {
            authenticated: true,
            state: "authenticated".to_string(),
            message: "已登录".to_string(),
            ..Default::default()
        });
    }

    // 之前已经发起过、还在等待扫码的操作：直接复用并重新取二维码
    let existing = state.login.lock().unwrap().clone();
    if let Some(session) = existing {
        if session.account_id == account.id {
            if let Ok(mut view) = poll_login_inner(&state).await {
                if view.authenticated {
                    return Ok(view);
                }
                if matches!(
                    view.state.as_str(),
                    "awaiting_scan" | "awaiting_approval" | "starting" | "running" | "queued"
                ) {
                    if let Ok(url) = qr_data_url(&daemon, &session.account_id, &session.op_id).await {
                        view.qr_data_url = Some(url);
                    }
                    return Ok(view);
                }
            }
        }
    }

    let idem = format!("wxbot-ui-login-{}", unix_millis());
    let body = json!({
        "strategy": "qr",
        "forceQr": true,
        "timeoutSeconds": 600,
        "qrRefresh": { "mode": "auto", "maxRefreshes": 3 }
    });
    let op = daemon
        .post_json(
            &format!("/v1/accounts/{}/auth/login", daemon::enc(&account.id)),
            &body,
            Some(idem.as_str()),
        )
        .await?;
    let op_id = op
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "daemon 未返回登录操作 ID".to_string())?
        .to_string();
    *state.login.lock().unwrap() = Some(LoginSession {
        account_id: account.id.clone(),
        op_id: op_id.clone(),
    });

    // 等二维码生成出来（最多约 15 秒）
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let Ok(mut view) = poll_login_inner(&state).await else {
            continue;
        };
        if view.authenticated {
            return Ok(view);
        }
        if matches!(view.state.as_str(), "failed" | "expired" | "cancelled") {
            return Ok(view);
        }
        if view.qr_generation > 0 {
            if let Ok(url) = qr_data_url(&daemon, &account.id, &op_id).await {
                view.qr_data_url = Some(url);
                return Ok(view);
            }
        }
    }
    Ok(LoginView {
        authenticated: false,
        state: "starting".to_string(),
        qr_generation: 0,
        qr_data_url: None,
        message: "二维码还在生成，请稍后点「刷新二维码」".to_string(),
    })
}

#[tauri::command]
async fn poll_login(app: AppHandle) -> Result<LoginView, String> {
    let state = app.state::<AppState>();
    poll_login_inner(&state).await
}

#[tauri::command]
async fn fetch_qr(app: AppHandle) -> Result<String, String> {
    let state = app.state::<AppState>();
    let session = state
        .login
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| "请先点击「获取登录二维码」".to_string())?;
    let daemon = state.daemon.clone();
    qr_data_url(&daemon, &session.account_id, &session.op_id).await
}

/// 界面上的「确认登录」按钮：
/// 手机微信确认后点它完成收尾；如果手机还没确认，返回当前进行到哪一步的提示。
#[tauri::command]
async fn confirm_login(app: AppHandle) -> Result<LoginView, String> {
    let state = app.state::<AppState>();
    let mut view = poll_login_inner(&state).await?;
    if !view.authenticated && view.message.is_empty() {
        view.message = match view.state.as_str() {
            "awaiting_approval" => "还差一步：请在手机微信上点击「确认登录」".to_string(),
            "awaiting_scan" => "请先用手机微信扫描左侧二维码".to_string(),
            "starting" | "running" | "queued" => "二维码还在生成，请稍候…".to_string(),
            "idle" => "请先点击「获取登录二维码」".to_string(),
            _ => "登录尚未完成，请稍候…".to_string(),
        };
    }
    Ok(view)
}

#[tauri::command]
async fn logout(app: AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let daemon = state.daemon.clone();
    let accounts = daemon.list_accounts().await?;
    if let Some(a) = accounts.first() {
        let idem = format!("wxbot-logout-{}", unix_millis());
        daemon
            .post_json(
                &format!("/v1/accounts/{}/logout", daemon::enc(&a.id)),
                &json!({}),
                Some(idem.as_str()),
            )
            .await?;
    }
    *state.login.lock().unwrap() = None;
    Ok(())
}

// ---------------------------------------------------------------------------
// 规则（关键词 → 固定回复）
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_rules(state: State<AppState>) -> Vec<Rule> {
    let rules: Vec<Rule> = state.rules.lock().unwrap().clone();
    rules
}

#[tauri::command]
fn save_rules(app: AppHandle, rules: Vec<Rule>) -> Result<Vec<Rule>, String> {
    let state = app.state::<AppState>();
    let mut cleaned: Vec<Rule> = Vec::with_capacity(rules.len());
    for (index, rule) in rules.into_iter().enumerate() {
        cleaned.push(rule.normalized(index)?);
    }
    write_rules_file(&state.rules_path, &cleaned)?;
    *state.rules.lock().unwrap() = cleaned.clone();
    Ok(cleaned)
}

/// 恢复内置关键词任务表：内置任务全部重新启用并恢复默认内容，用户自己加的规则保留。
#[tauri::command]
fn reset_builtin_rules(app: AppHandle) -> Result<Vec<Rule>, String> {
    let state = app.state::<AppState>();
    let current: Vec<Rule> = state.rules.lock().unwrap().clone();
    let cleaned: Vec<Rule> = builtin::reset_builtin(current)
        .into_iter()
        .enumerate()
        .map(|(i, r)| r.normalized(i))
        .collect::<Result<Vec<Rule>, String>>()?;
    write_rules_file(&state.rules_path, &cleaned)?;
    *state.rules.lock().unwrap() = cleaned.clone();
    Ok(cleaned)
}

// ---------------------------------------------------------------------------
// 聊天记录素材（私聊引用卡片发 存%名称 保存的合并转发素材）
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_materials(state: State<AppState>) -> Vec<Material> {
    state.materials.lock().unwrap().sorted()
}

/// 删除一个素材：返回删除后的素材列表（按保存时间从新到旧）。
#[tauri::command]
fn delete_material(app: AppHandle, alias: String) -> Result<Vec<Material>, String> {
    let state = app.state::<AppState>();
    let mut store = state.materials.lock().unwrap();
    let mut next = store.clone();
    if !next.remove(&alias) {
        return Err(format!("没有找到素材「{}」", alias.trim()));
    }
    write_materials(&state.materials_path, &next)?;
    *store = next;
    Ok(store.sorted())
}

// ---------------------------------------------------------------------------
// 群聊管理（读取所有群聊 + 每群是否启用机器人）
// ---------------------------------------------------------------------------

/// 读取当前登录的机器人账号；没登录时给出提示。
async fn authed_account(state: &AppState) -> Result<AccountInfo, String> {
    let accounts = state.daemon.list_accounts().await?;
    accounts
        .into_iter()
        .find(|a| a.authenticated)
        .ok_or_else(|| "请先在「登录」页完成微信扫码登录".to_string())
}

#[tauri::command]
fn get_groups(state: State<AppState>) -> Vec<GroupSetting> {
    state.groups.lock().unwrap().sorted()
}

/// 从 daemon 读取微信号加入的所有群聊（先尝试从微信同步一次群目录），
/// 合并进本地群设置（保留已有开关，新群默认关闭），返回完整列表。
#[tauri::command]
async fn refresh_groups(app: AppHandle) -> Result<Vec<GroupSetting>, String> {
    let state = app.state::<AppState>();
    ensure_daemon(&app).await?;
    let account = authed_account(&state).await?;
    let fetched = groups::sync_groups(&state.daemon, &account.id).await?;
    let (list, changed) = {
        let mut store = state.groups.lock().unwrap();
        let mut next = store.clone();
        let changed = next.merge_fetched(&fetched);
        if changed {
            groups::save_groups(&state.groups_path, &next)?;
            *store = next;
        }
        (store.sorted(), changed)
    };
    if changed || list.is_empty() {
        let enabled = list.iter().filter(|g| g.enabled).count();
        state.push_log(format!("已读取群聊列表：共 {} 个群，已启用 {} 个", list.len(), enabled));
    }
    Ok(list)
}

/// 打开 / 关闭某个群的机器人开关。
#[tauri::command]
fn set_group_enabled(app: AppHandle, id: String, name: String, enabled: bool) -> Result<Vec<GroupSetting>, String> {
    let state = app.state::<AppState>();
    if !id.ends_with("@chatroom") {
        return Err("无效的群 ID".to_string());
    }
    let mut store = state.groups.lock().unwrap();
    let mut next = store.clone();
    next.set_enabled(&id, &name, enabled);
    groups::save_groups(&state.groups_path, &next)?;
    *store = next;
    let list = store.sorted();
    drop(store);
    if let Some(g) = list.iter().find(|g| g.id == id) {
        let label = if g.enabled { "已启用机器人" } else { "已停用机器人" };
        state.push_log(format!("群「{}」{}", g.name, label));
    }
    Ok(list)
}

/// 一键开启 / 关闭全部群聊的机器人开关。
#[tauri::command]
fn set_all_groups_enabled(app: AppHandle, enabled: bool) -> Result<Vec<GroupSetting>, String> {
    let state = app.state::<AppState>();
    let mut store = state.groups.lock().unwrap();
    let mut next = store.clone();
    let changed = next.set_all(enabled);
    if changed {
        groups::save_groups(&state.groups_path, &next)?;
        *store = next;
    }
    let list = store.sorted();
    drop(store);
    state.push_log(format!("已{}全部群聊的机器人", if enabled { "开启" } else { "关闭" }));
    Ok(list)
}

// ---------------------------------------------------------------------------
// 内置玩法 & 常用功能（每个功能单独开关）
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_features(state: State<AppState>) -> Vec<FeatureInfo> {
    let store = state.features.lock().unwrap();
    features::catalog(&store)
}

#[tauri::command]
fn set_feature(app: AppHandle, id: String, enabled: bool) -> Result<Vec<FeatureInfo>, String> {
    let state = app.state::<AppState>();
    let mut guard = state.features.lock().unwrap();
    let mut next = guard.clone();
    features::set_feature(&mut next, &id, enabled)?;
    features::save_features(&state.features_path, &next)?;
    *guard = next;
    let list = features::catalog(&guard);
    drop(guard);
    if let Some(f) = list.iter().find(|f| f.id == id) {
        state.push_log(format!("内置玩法「{}」{}", f.name, if enabled { "已开启" } else { "已关闭" }));
    }
    Ok(list)
}

#[tauri::command]
fn set_all_features(app: AppHandle, enabled: bool) -> Result<Vec<FeatureInfo>, String> {
    let state = app.state::<AppState>();
    let mut guard = state.features.lock().unwrap();
    let mut next = guard.clone();
    features::set_all(&mut next, enabled);
    features::save_features(&state.features_path, &next)?;
    *guard = next;
    let list = features::catalog(&guard);
    drop(guard);
    state.push_log(format!("内置玩法已全部{}", if enabled { "开启" } else { "关闭" }));
    Ok(list)
}

// ---------------------------------------------------------------------------
// 定时发送（给已保存的消息设置日期 + 时间，到点自动发到指定群）
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_schedules(state: State<AppState>) -> Vec<Schedule> {
    state.schedules.lock().unwrap().sorted()
}

#[tauri::command]
fn create_schedule(
    app: AppHandle,
    kind: String,
    rule: String,
    alias: String,
    text: String,
    title: String,
    at: u64,
    repeat: String,
    groups: Vec<String>,
) -> Result<Vec<Schedule>, String> {
    let state = app.state::<AppState>();
    if kind == "rule" {
        let rules = state.rules.lock().unwrap();
        if !rules.iter().any(|r| r.id == rule) {
            return Err("要定时发送的规则不存在（可能已被删除）".to_string());
        }
    } else if kind == "forward" {
        let mats = state.materials.lock().unwrap();
        if mats.find(&alias).is_none() {
            return Err(format!("没有找到素材「{alias}」，请先私聊机器人保存素材"));
        }
    }
    let sched = schedules::build_schedule(&kind, &rule, &alias, &text, &title, at, &repeat, &groups)?;
    let mut store = state.schedules.lock().unwrap();
    let mut next = store.clone();
    next.add(sched.clone());
    schedules::save_schedules(&state.schedules_path, &next)?;
    *store = next;
    let list = store.sorted();
    drop(store);
    state.push_log(format!("已添加定时任务「{}」", sched.title));
    Ok(list)
}

#[tauri::command]
fn toggle_schedule_pause(app: AppHandle, id: String, paused: bool) -> Result<Vec<Schedule>, String> {
    let state = app.state::<AppState>();
    let mut store = state.schedules.lock().unwrap();
    let mut next = store.clone();
    if !next.toggle_pause(&id, paused) {
        return Err("没有找到该待发送任务".to_string());
    }
    schedules::save_schedules(&state.schedules_path, &next)?;
    *store = next;
    let list = store.sorted();
    drop(store);
    state.push_log(format!("定时任务已{}", if paused { "暂停" } else { "恢复" }));
    Ok(list)
}

#[tauri::command]
fn delete_schedule(app: AppHandle, id: String) -> Result<Vec<Schedule>, String> {
    let state = app.state::<AppState>();
    let mut store = state.schedules.lock().unwrap();
    let mut next = store.clone();
    let removed = next.remove(&id);
    if removed {
        schedules::save_schedules(&state.schedules_path, &next)?;
        *store = next;
    }
    let list = store.sorted();
    drop(store);
    if removed {
        state.push_log("已删除一条定时任务");
    }
    Ok(list)
}

#[tauri::command]
fn clear_done_schedules(app: AppHandle) -> Result<Vec<Schedule>, String> {
    let state = app.state::<AppState>();
    let mut store = state.schedules.lock().unwrap();
    let mut next = store.clone();
    let removed = next.clear_done();
    if removed > 0 {
        schedules::save_schedules(&state.schedules_path, &next)?;
        *store = next;
    }
    let list = store.sorted();
    drop(store);
    if removed > 0 {
        state.push_log(format!("已清理 {removed} 条已处理的定时任务"));
    }
    Ok(list)
}

// ---------------------------------------------------------------------------
// 设置与关于
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_settings(state: State<AppState>) -> Settings {
    let settings: Settings = state.settings.lock().unwrap().clone();
    settings
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: Settings) -> Result<Settings, String> {
    let state = app.state::<AppState>();
    let cleaned = settings.normalized();
    write_settings_file(&state.settings_path, &cleaned)?;
    *state.settings.lock().unwrap() = cleaned.clone();
    Ok(cleaned)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub daemon_base: String,
    pub data_dir: String,
    pub rules_path: String,
    pub settings_path: String,
}

#[tauri::command]
fn get_app_info(app: AppHandle) -> AppInfo {
    let state = app.state::<AppState>();
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        daemon_base: state.daemon.base.clone(),
        data_dir: state
            .rules_path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        rules_path: state.rules_path.display().to_string(),
        settings_path: state.settings_path.display().to_string(),
    }
}

// ---------------------------------------------------------------------------
// 机器人开关与日志
// ---------------------------------------------------------------------------

#[tauri::command]
async fn start_bot(app: AppHandle) -> Result<BotStatus, String> {
    let state = app.state::<AppState>();
    {
        let guard = state.bot.lock().unwrap();
        if guard.running {
            return Ok(guard.to_status());
        }
    }
    ensure_daemon(&app).await?;
    let daemon = state.daemon.clone();
    let accounts = daemon.list_accounts().await?;
    let account = accounts
        .into_iter()
        .find(|a| a.authenticated)
        .ok_or_else(|| "请先完成微信扫码登录".to_string())?;
    // 启动前顺手刷新一次群聊列表（失败不影响启动），保证「群聊」页尽量是最新的
    if let Ok(fetched) = groups::fetch_groups(&daemon, &account.id).await {
        if !fetched.is_empty() {
            let mut store = state.groups.lock().unwrap();
            let mut next = store.clone();
            if next.merge_fetched(&fetched) {
                let _ = groups::save_groups(&state.groups_path, &next);
                *store = next;
            }
        }
    }
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut guard = state.bot.lock().unwrap();
        if guard.running {
            return Ok(guard.to_status());
        }
        guard.running = true;
        guard.stop = Some(stop.clone());
        guard.handled = 0;
        guard.account_id = account.id.clone();
        guard.last_error.clear();
        let mut own_names = Vec::new();
        if let Some(u) = account.own_username.as_deref() {
            let u = u.trim();
            if !u.is_empty() {
                own_names.push(u.to_string());
            }
        }
        if let Some(a) = account.alias.as_deref() {
            let a = a.trim();
            if !a.is_empty() && !own_names.iter().any(|x| x == a) {
                own_names.push(a.to_string());
            }
        }
        guard.own_names = own_names;
    }
    state.push_log(format!("机器人已启动，正在监听账号 {} 的群消息…", account.id));
    let app2 = app.clone();
    let acc_id = account.id.clone();
    let daemon2 = daemon.clone();
    let stop2 = stop.clone();
    tauri::async_runtime::spawn(async move {
        bot::run(app2, daemon, acc_id, stop).await;
    });
    let app3 = app.clone();
    let acc_id2 = account.id.clone();
    tauri::async_runtime::spawn(async move {
        schedules::run(app3, daemon2, acc_id2, stop2).await;
    });
    let guard = state.bot.lock().unwrap();
    Ok(guard.to_status())
}

#[tauri::command]
fn stop_bot(app: AppHandle) -> BotStatus {
    let state = app.state::<AppState>();
    let mut guard = state.bot.lock().unwrap();
    if let Some(stop) = guard.stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    let was_running = guard.running;
    guard.running = false;
    let status = guard.to_status();
    drop(guard);
    if was_running {
        state.push_log("机器人已停止");
    }
    status
}

#[tauri::command]
fn bot_status(app: AppHandle) -> BotStatus {
    let state = app.state::<AppState>();
    let status = state.bot.lock().unwrap().to_status();
    status
}

/// 「设置 → 测试天气」：用当前天气数据源查一次，返回拼好的回复文案（失败原因也会写在文案里）。
#[tauri::command]
async fn test_weather(app: AppHandle, city: String) -> Result<String, String> {
    let state = app.state::<AppState>();
    let settings = state.settings.lock().unwrap().clone();
    let http = state.daemon.http.clone();
    let q = features::weather_query_for(&city);
    Ok(features::weather_text(&http, &q, &settings).await)
}

#[tauri::command]
async fn test_api_rule(
    app: AppHandle,
    api: crate::rules::ApiConfig,
    sample: String,
    keyword: String,
) -> Result<String, String> {
    let state = app.state::<AppState>();
    let http = state.daemon.http.clone();
    let kw = if keyword.trim().is_empty() {
        "测试".to_string()
    } else {
        keyword.trim().to_string()
    };
    let text = if sample.trim().is_empty() {
        kw.clone()
    } else {
        sample.trim().to_string()
    };
    let ctx = crate::rules::RenderCtx {
        keyword: &kw,
        text: &text,
        sender: "test_user",
        sender_name: "测试用户",
        group: "test@chatroom",
    };
    let out = bot::call_api(&http, &api, &ctx).await?;
    Ok(match out {
        bot::Outgoing::Text(t) => t,
        other => bot::brief_of(&other),
    })
}

#[tauri::command]
async fn test_ai(app: AppHandle, settings: Settings, prompt: String) -> Result<String, String> {
    let state = app.state::<AppState>();
    let http = state.daemon.http.clone();
    let q = if prompt.trim().is_empty() {
        "你好，请用一句话介绍一下自己。"
    } else {
        prompt.trim()
    };
    let mut hist = Vec::new();
    ai::chat(&http, &settings.normalized(), &mut hist, "测试用户", q).await
}

#[tauri::command]
fn clear_ai_history(app: AppHandle) -> usize {
    let state = app.state::<AppState>();
    let mut map = state.ai_history.lock().unwrap();
    let n = map.len();
    map.clear();
    if n > 0 {
        state.push_log(format!("已清空 {n} 个会话的 AI 对话记忆"));
    }
    n
}

#[tauri::command]
fn export_rules_json(state: State<AppState>) -> Result<String, String> {
    let rules: Vec<Rule> = state
        .rules
        .lock()
        .unwrap()
        .iter()
        .filter(|r| !r.builtin)
        .cloned()
        .collect();
    let payload = json!({
        "app": "wxbot",
        "version": env!("CARGO_PKG_VERSION"),
        "rules": rules,
    });
    serde_json::to_string_pretty(&payload).map_err(|e| format!("序列化失败：{e}"))
}

#[tauri::command]
fn import_rules_json(app: AppHandle, raw: String, mode: String) -> Result<Vec<Rule>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("导入内容为空".to_string());
    }
    let val: Value = serde_json::from_str(trimmed).map_err(|e| format!("JSON 格式有误：{e}"))?;
    let list_val = if val.is_array() {
        val
    } else if let Some(arr) = val.get("rules") {
        arr.clone()
    } else {
        return Err("JSON 里找不到 rules 数组".to_string());
    };
    let incoming: Vec<Rule> =
        serde_json::from_value(list_val).map_err(|e| format!("规则字段解析失败：{e}"))?;
    let incoming: Vec<Rule> = incoming
        .into_iter()
        .filter(|r| !r.builtin && !r.id.starts_with(builtin::BUILTIN_PREFIX))
        .collect();

    let state = app.state::<AppState>();
    let current = state.rules.lock().unwrap().clone();
    let mut next: Vec<Rule> = if mode == "replace" {
        current.into_iter().filter(|r| r.builtin).collect()
    } else {
        current
    };
    for mut r in incoming {
        if mode != "replace" {
            if !r.id.is_empty() && next.iter().any(|x| x.id == r.id) {
                r.id.clear();
            }
        }
        next.push(r);
    }

    let mut cleaned: Vec<Rule> = Vec::with_capacity(next.len());
    for (i, r) in next.into_iter().enumerate() {
        cleaned.push(r.normalized(i)?);
    }
    write_rules_file(&state.rules_path, &cleaned)?;
    *state.rules.lock().unwrap() = cleaned.clone();
    state.push_log(format!(
        "已{}规则（共 {} 条）",
        if mode == "replace" { "覆盖导入" } else { "合并导入" },
        cleaned.iter().filter(|r| !r.builtin).count()
    ));
    Ok(cleaned)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulateResult {
    pub matched_by: String,
    pub title: String,
    pub reply_preview: String,
    pub note: String,
}

#[tauri::command]
fn simulate_match(app: AppHandle, thread: String, text: String) -> SimulateResult {
    let state = app.state::<AppState>();
    let settings = state.settings.lock().unwrap().clone();
    let rules = state.rules.lock().unwrap().clone();
    let features_store = state.features.lock().unwrap().clone();
    let groups_store = state.groups.lock().unwrap().clone();
    let own_names = state.bot.lock().unwrap().own_names.clone();

    let t = text.trim();
    let clean_text = crate::rules::strip_leading_mentions(t);
    if clean_text.is_empty() {
        return SimulateResult {
            matched_by: "none".to_string(),
            title: "未触发".to_string(),
            reply_preview: String::new(),
            note: "消息内容为空".to_string(),
        };
    }

    let is_group = thread.ends_with("@chatroom");
    let group_note = if is_group && !thread.is_empty() && !groups_store.is_enabled(&thread) {
        "（提示：当前所选群聊尚未开启机器人开关）"
    } else {
        ""
    };

    if let Some(hit) = features::match_feature(&features_store, &clean_text) {
        return SimulateResult {
            matched_by: "feature".to_string(),
            title: format!("内置玩法 · {}", hit.title),
            reply_preview: "将执行对应内置玩法并回复".to_string(),
            note: format!("优先级最高{group_note}"),
        };
    }

    for (idx, rule) in rules.iter().enumerate() {
        if !thread.is_empty() && !rule.in_scope(&thread) {
            continue;
        }
        if let Some(kw) = rule.matches(&clean_text) {
            let ctx = crate::rules::RenderCtx {
                keyword: &kw,
                text: &clean_text,
                sender: "wxid_demo",
                sender_name: "演示群友",
                group: if thread.is_empty() { "demo@chatroom" } else { &thread },
            };
            let preview = if rule.action == "api" {
                format!("调用接口：{} {}", rule.api.method, crate::rules::render_template(&rule.api.url, &ctx))
            } else {
                bot::plan_static(rule, &ctx)
                    .map(|o| bot::brief_of(&o))
                    .unwrap_or_else(|| "（回复内容为空）".to_string())
            };
            let mut extras = Vec::new();
            if rule.cooldown_secs > 0 {
                extras.push(format!("冷却 {}s", rule.cooldown_secs));
            }
            if rule.reply_chance < 100 {
                extras.push(format!("概率 {}%", rule.reply_chance));
            }
            let extra_str = if extras.is_empty() {
                String::new()
            } else {
                format!(" · {}", extras.join(" / "))
            };
            return SimulateResult {
                matched_by: if rule.builtin { "builtin".to_string() } else { "rule".to_string() },
                title: format!(
                    "{} #{} · 命中「{kw}」",
                    if rule.builtin { "内置任务" } else if rule.action == "api" { "接口回复" } else { "固定回复" },
                    idx + 1
                ),
                reply_preview: preview,
                note: format!("匹配方式：{}{} {group_note}", rule.match_mode, extra_str),
            };
        }
    }

    let mentioned = own_names.iter().any(|own| !own.is_empty() && t.starts_with(&format!("@{own}")));
    if settings.ai_enabled {
        if ai::is_reset_command(&clean_text) {
            return SimulateResult {
                matched_by: "ai".to_string(),
                title: "AI 对话 · 清空记忆".to_string(),
                reply_preview: "将清空当前会话的 AI 对话上下文".to_string(),
                note: group_note.to_string(),
            };
        }
        if let Some(prompt) = ai::match_trigger(&settings, &thread, &clean_text, mentioned) {
            return SimulateResult {
                matched_by: "ai".to_string(),
                title: format!("AI 对话（{}）", settings.ai_model),
                reply_preview: format!("将提问：{prompt}"),
                note: group_note.to_string(),
            };
        }
    }

    SimulateResult {
        matched_by: "none".to_string(),
        title: "未命中任何规则".to_string(),
        reply_preview: String::new(),
        note: format!("这条消息不会被自动回复{group_note}"),
    }
}

#[tauri::command]
fn get_logs(state: State<AppState>) -> Vec<LogItem> {
    let logs: Vec<LogItem> = state.logs.lock().unwrap().iter().cloned().collect();
    logs
}

// ---------------------------------------------------------------------------
// 系统托盘 & 关闭到托盘
// ---------------------------------------------------------------------------

/// 只有从托盘菜单点「退出 wxbot」时才会置 true，用来放行窗口关闭事件。
static QUITTING: AtomicBool = AtomicBool::new(false);

/// 从托盘恢复并聚焦主窗口。
fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

/// 创建系统托盘：左键单击恢复窗口，右键弹出「显示主界面 / 退出 wxbot」。
fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show_item = MenuItem::with_id(app, "tray-show", "显示主界面", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "tray-quit", "退出 wxbot", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id("wxbot-tray")
        .tooltip("wxbot · 微信群关键词回复（右键可退出）")
        .menu(&menu)
        // 左键不弹菜单，改为恢复窗口；右键才弹菜单
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray-show" => show_main_window(app),
            "tray-quit" => {
                QUITTING.store(true, Ordering::SeqCst);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let state = AppState::new(app.handle());
            app.manage(state);
            // 点窗口右上角关闭按钮时：不退出，只隐藏到系统托盘，机器人和定时任务继续在后台跑
            if let Some(win) = app.get_webview_window("main") {
                let w = win.clone();
                win.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        if !QUITTING.load(Ordering::SeqCst) {
                            api.prevent_close();
                            let _ = w.hide();
                            let app_handle = w.app_handle().clone();
                            if let Some(st) = app_handle.try_state::<AppState>() {
                                st.push_log("窗口已隐藏到系统托盘（机器人和定时任务继续在后台运行）；右键托盘图标 → 退出 wxbot 才会真正退出");
                            }
                        }
                    }
                });
            }
            setup_tray(app)?;
            // 启动后顺手把 daemon 拉起来（失败也没关系，界面会提示）
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let _ = ensure_daemon(&handle).await;
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_overview,
            start_login,
            poll_login,
            fetch_qr,
            confirm_login,
            logout,
            get_rules,
            save_rules,
            reset_builtin_rules,
            get_materials,
            delete_material,
            get_groups,
            refresh_groups,
            set_group_enabled,
            set_all_groups_enabled,
            get_features,
            set_feature,
            set_all_features,
            get_schedules,
            create_schedule,
            toggle_schedule_pause,
            delete_schedule,
            clear_done_schedules,
            get_settings,
            save_settings,
            test_weather,
            test_api_rule,
            test_ai,
            clear_ai_history,
            export_rules_json,
            import_rules_json,
            simulate_match,
            get_app_info,
            start_bot,
            stop_bot,
            bot_status,
            get_logs
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}