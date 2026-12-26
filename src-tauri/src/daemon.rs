//! 对本地 agent-wechat daemon HTTP API 的薄封装。
//! daemon 默认监听 127.0.0.1:6174，除 /health 外的接口都需要
//! 来自 `%LOCALAPPDATA%\agent-wechat\api-token` 的 owner token 作为 Bearer。

use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

pub const BASE_URL: &str = "http://127.0.0.1:6174";

/// 账号信息（只取我们关心的字段）。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub id: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub authenticated: bool,
    #[serde(default)]
    pub connection: Option<String>,
    #[serde(default)]
    pub own_username: Option<String>,
}

#[derive(Clone)]
pub struct Daemon {
    pub base: String,
    pub http: reqwest::Client,
}

impl Daemon {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("build http client");
        Self {
            base: BASE_URL.to_string(),
            http,
        }
    }

    /// 读取 daemon 的 owner token。
    pub fn token(&self) -> Result<String, String> {
        let local = std::env::var("LOCALAPPDATA").map_err(|_| "找不到 LOCALAPPDATA 环境变量".to_string())?;
        let path = PathBuf::from(local).join("agent-wechat").join("api-token");
        std::fs::read_to_string(&path)
            .map(|s| s.trim().to_string())
            .map_err(|e| format!("读取 daemon 访问令牌失败（{}）：{e}", path.display()))
    }

    /// 探测 daemon 是否在线（无需鉴权）。
    pub async fn health(&self) -> bool {
        match self
            .http
            .get(format!("{}/health", self.base))
            .timeout(Duration::from_secs(3))
            .send()
            .await
        {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    pub async fn get_json(&self, path: &str) -> Result<Value, String> {
        let token = self.token()?;
        let resp = self
            .http
            .get(format!("{}{}", self.base, path))
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| format!("请求 daemon 失败：{e}"))?;
        parse_json(resp, "GET", path).await
    }

    pub async fn post_json(&self, path: &str, body: &Value, idem: Option<&str>) -> Result<Value, String> {
        let token = self.token()?;
        let mut req = self
            .http
            .post(format!("{}{}", self.base, path))
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/json")
            .json(body);
        if let Some(key) = idem {
            req = req.header("Idempotency-Key", key);
        }
        let resp = req.send().await.map_err(|e| format!("请求 daemon 失败：{e}"))?;
        parse_json(resp, "POST", path).await
    }

    /// 上传图片 / 语音 / 视频等源文件到 daemon，返回 `sourceId`（发送媒体时要用）。
    /// 大文件上传可能较慢，单独放宽超时。
    pub async fn upload_bytes(&self, account: &str, file_name: &str, mime: &str, bytes: Vec<u8>) -> Result<String, String> {
        let token = self.token()?;
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name(file_name.to_string())
            .mime_str(mime)
            .map_err(|e| format!("设置文件类型失败：{e}"))?;
        let form = reqwest::multipart::Form::new().part("file", part);
        let path = format!("/v1/accounts/{}/uploads", enc(account));
        let resp = self
            .http
            .post(format!("{}{}", self.base, path))
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/json")
            .multipart(form)
            .timeout(Duration::from_secs(300))
            .send()
            .await
            .map_err(|e| format!("上传媒体失败：{e}"))?;
        let value = parse_json(resp, "POST", &path).await?;
        value
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| "上传成功但没有返回文件 ID".to_string())
    }

    /// 获取二进制响应（用于二维码 PNG），返回 (content-type, bytes)。
    pub async fn get_bytes(&self, path: &str) -> Result<(String, Vec<u8>), String> {
        let token = self.token()?;
        let resp = self
            .http
            .get(format!("{}{}", self.base, path))
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .await
            .map_err(|e| format!("请求 daemon 失败：{e}"))?;
        let status = resp.status();
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let bytes = resp.bytes().await.map_err(|e| format!("读取响应失败：{e}"))?.to_vec();
        if !status.is_success() {
            let short: String = String::from_utf8_lossy(&bytes).chars().take(240).collect();
            return Err(format!("HTTP {}：{}", status.as_u16(), short));
        }
        Ok((content_type, bytes))
    }

    pub async fn list_accounts(&self) -> Result<Vec<AccountInfo>, String> {
        let value = self.get_json("/v1/accounts").await?;
        let items = value.get("items").cloned().unwrap_or_else(|| Value::Array(vec![]));
        serde_json::from_value(items).map_err(|e| format!("解析账号列表失败：{e}"))
    }
}

async fn parse_json(resp: reqwest::Response, method: &str, path: &str) -> Result<Value, String> {
    let status = resp.status();
    let text = resp.text().await.map_err(|e| format!("读取响应失败：{e}"))?;
    if !status.is_success() {
        let short: String = text.chars().take(240).collect();
        return Err(format!("{method} {path} 失败：HTTP {} {}", status.as_u16(), short));
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| format!("解析 JSON 失败：{e}"))
}

/// 极简 URL 百分号编码（路径 / 查询参数通用）。
pub fn enc(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}