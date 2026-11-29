//! Quark Drive integration. The remote API is unofficial and may change.
use crate::{
    activity,
    api::{self, Reply, ok},
    paths,
    store::{self, App, Store, User},
};
use anyhow::{Context, Result, bail};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use sha1::Sha1;
use sha1::digest::core_api::Block;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Condvar, Mutex, atomic::Ordering};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering as AtomicOrdering},
    time::{SystemTime, UNIX_EPOCH},
};

const BASE: &str = "https://open-api-drive.quark.cn";
const CLIENT_ID: &str = "third_party_agent";
const SIGN_KEY: &str = "cf134812e2de4032bd1cb7c3727e84b3";
const DEVICE_NAME: &str = "HomeNAS";
const AUTH_WINDOW_MS: i64 = 1_200_000;
const UPLOAD_PART_MAX_ATTEMPTS: u8 = 6;
// Keep throttled uploads in larger reads so Windows does not sleep per tiny body chunk.
const OSS_UPLOAD_READ_CHUNK_MAX: usize = 64 * 1024;
pub const DEFAULT_UPLOAD_CONCURRENCY: usize = 5;
pub const MAX_UPLOAD_CONCURRENCY: usize = 10;
pub const EXCLUDED_DIRECTORY_OPTIONS: [&str; 3] = [".git", "node_modules", ".venv"];

pub struct UploadConcurrencyLimiter {
    limit: AtomicU64,
    active: Mutex<usize>,
    changed: Condvar,
}

impl UploadConcurrencyLimiter {
    pub fn new(limit: usize) -> Self {
        Self {
            limit: AtomicU64::new(limit.clamp(1, MAX_UPLOAD_CONCURRENCY) as u64),
            active: Mutex::new(0),
            changed: Condvar::new(),
        }
    }

    pub fn set(&self, limit: usize) {
        self.limit.store(
            limit.clamp(1, MAX_UPLOAD_CONCURRENCY) as u64,
            AtomicOrdering::Release,
        );
        self.changed.notify_all();
    }

    pub fn current(&self) -> usize {
        self.limit.load(AtomicOrdering::Acquire) as usize
    }

    fn active(&self) -> usize {
        *self.active.lock().unwrap()
    }

    fn acquire<'a>(&'a self, cancelled: &std::sync::atomic::AtomicBool) -> Option<UploadSlot<'a>> {
        let mut active = self.active.lock().unwrap();
        while *active >= self.current() && !cancelled.load(AtomicOrdering::Acquire) {
            active = self.changed.wait(active).unwrap();
        }
        if cancelled.load(AtomicOrdering::Acquire) {
            return None;
        }
        *active += 1;
        Some(UploadSlot { limiter: self })
    }

    fn wake_all(&self) {
        self.changed.notify_all();
    }
}

struct UploadSlot<'a> {
    limiter: &'a UploadConcurrencyLimiter,
}

impl Drop for UploadSlot<'_> {
    fn drop(&mut self) {
        let mut active = self.limiter.active.lock().unwrap();
        *active = active.saturating_sub(1);
        self.limiter.changed.notify_all();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileCheckpoint {
    size: u64,
    modified_ns: i64,
}

#[derive(Default)]
struct CheckpointSnapshot {
    directories: HashMap<(i64, String), String>,
    files: HashMap<(i64, String), FileCheckpoint>,
}

struct CloudUploadTask {
    root_id: i64,
    source: PathBuf,
    relative: String,
    name: String,
    parent: String,
    checkpoint: FileCheckpoint,
}

pub fn initialize(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS cloud_sync_checkpoint_state(
            id INTEGER PRIMARY KEY CHECK(id=1), plan_key TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS cloud_sync_checkpoints(
            kind TEXT NOT NULL CHECK(kind IN ('directory','file')),
            root_id INTEGER NOT NULL,
            relative_path TEXT NOT NULL,
            source_size INTEGER,
            modified_ns INTEGER,
            remote_fid TEXT,
            PRIMARY KEY(kind,root_id,relative_path),
            CHECK((kind='directory' AND source_size IS NULL AND modified_ns IS NULL AND remote_fid IS NOT NULL)
               OR (kind='file' AND source_size IS NOT NULL AND modified_ns IS NOT NULL AND remote_fid IS NULL))
        );",
    )?;
    Ok(())
}

pub(crate) fn excluded_directory(name: &std::ffi::OsStr, excluded: &[String]) -> bool {
    let name = name.to_string_lossy();
    excluded
        .iter()
        .any(|value| name.eq_ignore_ascii_case(value))
}

pub struct BandwidthLimiter {
    bandwidth_kbps: AtomicU64,
    window: std::sync::Mutex<(std::time::Instant, u64)>,
}

impl BandwidthLimiter {
    pub fn new(bandwidth_kbps: u64) -> Self {
        Self {
            bandwidth_kbps: AtomicU64::new(bandwidth_kbps),
            window: std::sync::Mutex::new((std::time::Instant::now(), 0)),
        }
    }

    pub fn set(&self, bandwidth_kbps: u64) {
        self.bandwidth_kbps
            .store(bandwidth_kbps, AtomicOrdering::Release);
        *self.window.lock().unwrap() = (std::time::Instant::now(), 0);
    }

    #[cfg(test)]
    pub fn current(&self) -> u64 {
        self.bandwidth_kbps.load(AtomicOrdering::Acquire)
    }

    fn next_read_size(&self, max_size: usize) -> usize {
        loop {
            let bandwidth = self.bandwidth_kbps.load(AtomicOrdering::Acquire);
            if bandwidth == 0 {
                return max_size;
            }
            let rate = bandwidth * 1024;
            let chunk = ((rate / 10).max(1) as usize)
                .min(OSS_UPLOAD_READ_CHUNK_MAX)
                .min(max_size);
            let wait = {
                let mut window = self.window.lock().unwrap();
                let due =
                    window.0 + std::time::Duration::from_secs_f64(window.1 as f64 / rate as f64);
                let now = std::time::Instant::now();
                if due <= now {
                    window.1 = window.1.saturating_add(chunk as u64);
                    return chunk;
                }
                due - now
            };
            if !wait.is_zero() {
                std::thread::sleep(wait.min(std::time::Duration::from_millis(100)));
            }
        }
    }
}

struct ThrottledReader {
    file: fs::File,
    limiter: Arc<BandwidthLimiter>,
}

fn upload_reader_chunk_limit() -> usize {
    #[cfg(test)]
    if let Some(limit) = std::env::var("HOMENAS_LIVE_QUARK_READ_CHUNK_BYTES")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|limit| *limit > 0)
    {
        return limit.min(1024 * 1024);
    }
    OSS_UPLOAD_READ_CHUNK_MAX
}

impl Read for ThrottledReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let max_chunk = self
            .limiter
            .next_read_size(buffer.len())
            .min(upload_reader_chunk_limit());
        self.file.read(&mut buffer[..max_chunk])
    }
}

fn safe_remote_text(value: &str, max_chars: usize) -> String {
    static URLS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?i)https?://[^\s"'<>]+"#).expect("valid URL redaction expression")
    });
    static CREDENTIALS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(access_token|refresh_token|authorization|signature|cookie)\s*[=:]\s*[^\s,;&]+",
        )
        .expect("valid credential redaction expression")
    });
    static OPAQUE_VALUES: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"[A-Za-z0-9_\-]{96,}").expect("valid opaque value redaction expression")
    });

    let value = URLS.replace_all(value, "[链接已隐藏]");
    let value = CREDENTIALS.replace_all(&value, "$1=[已隐藏]");
    let value = OPAQUE_VALUES.replace_all(&value, "[标识已隐藏]");
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

fn envelope_text(envelope: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        let value = &envelope[*key];
        let value = value
            .as_str()
            .map(str::to_string)
            .or_else(|| value.as_i64().map(|value| value.to_string()))?;
        (!value.trim().is_empty()).then_some(value)
    })
}

fn cloud_api_error(
    status: reqwest::StatusCode,
    path: &str,
    envelope: &Value,
    header_request_id: Option<&str>,
) -> String {
    let code = envelope_text(envelope, &["error_code", "err_code", "errno", "code"])
        .map(|value| safe_remote_text(&value, 80));
    let request_id = envelope_text(
        envelope,
        &["request_id", "req_id", "trace_id", "traceId", "requestId"],
    )
    .or_else(|| header_request_id.map(str::to_string))
    .map(|value| safe_remote_text(&value, 100));
    let message = envelope_text(envelope, &["agent_msg", "error_info", "message", "msg"])
        .map(|value| safe_remote_text(&value, 240))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "夸克接口返回错误".into());

    let mut metadata = vec![format!("HTTP {status}")];
    if let Some(code) = code {
        metadata.push(format!("code={code}"));
    }
    if let Some(request_id) = request_id {
        metadata.push(format!("request_id={request_id}"));
    }
    format!(
        "夸克接口 {path} 请求失败（{}）：{message}",
        metadata.join(", ")
    )
}

fn owner(s: &Store, u: &User, local: bool) -> Result<()> {
    let current = store::user_by_id(s, u.id)?;
    if current.uuid != u.uuid {
        bail!("403:账号身份已变化");
    }
    current.owner()?;
    if !local {
        bail!("403:网盘连接只能在 NAS 本机管理");
    }
    Ok(())
}

fn token(s: &Store) -> Result<Option<Value>> {
    let encrypted = store::setting(s, "quarkToken", Value::Null);
    let Some(value) = encrypted.as_str() else {
        return Ok(None);
    };
    let bytes = hex::decode(value).context("夸克令牌数据损坏")?;
    let plain = crate::notes::decrypt(&s.key, &bytes, b"quark-token")?;
    Ok(Some(serde_json::from_slice(&plain)?))
}

fn save_token(s: &Store, value: &Value) -> Result<()> {
    let bytes = crate::notes::encrypt(&s.key, &serde_json::to_vec(value)?, b"quark-token")?;
    store::set_setting(s, "quarkToken", &json!(hex::encode(bytes)))
}

fn token_expiry(value: &Value) -> Option<i64> {
    for key in [
        "expiresAt",
        "access_token_expires_at",
        "access_token_expired_at",
    ] {
        let timestamp = value[key]
            .as_i64()
            .or_else(|| value[key].as_str().and_then(|raw| raw.parse().ok()));
        if let Some(timestamp) = timestamp {
            return Some(if timestamp < 10_000_000_000 {
                timestamp.saturating_mul(1000)
            } else {
                timestamp
            });
        }
    }
    value["expires_in"]
        .as_i64()
        .map(|seconds| crate::activity::now().saturating_add(seconds.saturating_mul(1000)))
}

fn rotate_token(mut saved: Value, force: bool) -> Result<Value> {
    if !force
        && token_expiry(&saved).is_some_and(|expires| expires > crate::activity::now() + 120_000)
    {
        return Ok(saved);
    }
    let refresh = saved["refreshToken"]
        .as_str()
        .context("夸克令牌已过期，请重新授权")?;
    let data = signed(
        "POST",
        "/agent/v1/oauth/access_token/rotate",
        None,
        None,
        Some(&json!({"refresh_token":refresh,"device_id":saved["deviceId"]})),
    )?;
    let access = data["access_token"]
        .as_str()
        .filter(|value| !value.is_empty())
        .context("夸克刷新响应缺少 access_token，请重新授权")?;
    saved["accessToken"] = json!(access);
    if let Some(value) = data["refresh_token"].as_str() {
        if !value.is_empty() {
            saved["refreshToken"] = json!(value);
        }
    }
    if let Some(value) = token_expiry(&data) {
        saved["expiresAt"] = json!(value);
    }
    Ok(saved)
}

fn refresh_token(s: &Store, saved: Value, force: bool) -> Result<Value> {
    let previous = saved.clone();
    let refreshed = rotate_token(saved, force)?;
    if refreshed != previous {
        save_token(s, &refreshed)?;
    }
    Ok(refreshed)
}

fn refresh_token_app(app: &App, saved: Value, force: bool) -> Result<Value> {
    let previous = saved.clone();
    let refreshed = rotate_token(saved, force)?;
    if refreshed != previous {
        let store = app.store.lock().unwrap();
        save_token(&store, &refreshed)?;
    }
    Ok(refreshed)
}

fn access_token_expired(error: &anyhow::Error) -> bool {
    let message = format!("{error:#}").to_lowercase();
    message.contains("access token")
        && (message.contains("过期") || message.contains("expired") || message.contains("expire"))
}

fn signed_with_refresh(app: &App, saved: &mut Value, path: &str, body: &Value) -> Result<Value> {
    signed_with_refresh_date(app, saved, path, body).map(|(value, _)| value)
}

fn signed_with_refresh_date(
    app: &App,
    saved: &mut Value,
    path: &str,
    body: &Value,
) -> Result<(Value, Option<String>)> {
    let request = |saved: &Value| -> Result<(Value, Option<String>)> {
        signed_response(
            "POST",
            path,
            Some(saved["accessToken"].as_str().context("夸克令牌无效")?),
            Some(saved["deviceId"].as_str().unwrap_or("")),
            Some(body),
        )
    };
    match request(saved) {
        Ok(response) => Ok(response),
        Err(error) if access_token_expired(&error) => {
            *saved = refresh_token_app(app, saved.clone(), true)
                .context("夸克访问令牌已过期，自动刷新失败，请重新授权")?;
            request(saved)
        }
        Err(error) => Err(error),
    }
}

fn signed(
    method: &str,
    path: &str,
    access: Option<&str>,
    device: Option<&str>,
    body: Option<&Value>,
) -> Result<Value> {
    signed_response(method, path, access, device, body).map(|(value, _)| value)
}

fn signed_response(
    method: &str,
    path: &str,
    access: Option<&str>,
    device: Option<&str>,
    body: Option<&Value>,
) -> Result<(Value, Option<String>)> {
    let tm = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_millis()
        .to_string();
    let digest = Sha256::digest(format!("{method}&{path}&{tm}&{SIGN_KEY}").as_bytes());
    let mut url = url::Url::parse(BASE)?;
    url.set_path(path);
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("req_id", &uuid::Uuid::new_v4().to_string());
        if let Some(value) = access {
            q.append_pair("access_token", value);
        }
        if let Some(value) = device {
            q.append_pair("device_id", value);
        }
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .no_proxy()
        .build()?;
    let mut req = client
        .request(method.parse()?, url)
        .header("x-pan-client-id", CLIENT_ID)
        .header("x-pan-tm", tm)
        .header("x-pan-token", hex::encode(digest))
        .header("Accept", "application/json");
    if let Some(value) = body {
        req = req.json(value);
    }
    let response = req
        .send()
        .map_err(|error| anyhow::anyhow!("夸克接口连接失败：{}", error.without_url()))?;
    let http_status = response.status();
    let response_date = response
        .headers()
        .get(reqwest::header::DATE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let request_id = response
        .headers()
        .get("x-request-id")
        .or_else(|| response.headers().get("x-trace-id"))
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let envelope: Value = response.json().map_err(|error| {
        anyhow::anyhow!(
            "夸克接口响应无效（HTTP {http_status}）：{}",
            error.without_url()
        )
    })?;
    if !http_status.is_success() || envelope["status"].as_i64() != Some(0) {
        bail!(
            "{}",
            cloud_api_error(http_status, path, &envelope, request_id.as_deref())
        );
    }
    Ok((envelope["data"].clone(), response_date))
}

fn signed_get(path: &str, params: &[(&str, &str)]) -> Result<Value> {
    let tm = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_millis()
        .to_string();
    let digest = Sha256::digest(format!("GET&{path}&{tm}&{SIGN_KEY}").as_bytes());
    let mut url = url::Url::parse(BASE)?;
    url.set_path(path);
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("req_id", &uuid::Uuid::new_v4().to_string());
        for (key, value) in params {
            q.append_pair(key, value);
        }
    }
    let response = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .no_proxy()
        .build()?
        .get(url)
        .header("x-pan-client-id", CLIENT_ID)
        .header("x-pan-tm", &tm)
        .header("x-pan-token", hex::encode(digest))
        .header("Accept", "application/json")
        .send()
        .map_err(|error| anyhow::anyhow!("夸克接口连接失败：{}", error.without_url()))?;
    let status = response.status();
    let request_id = response
        .headers()
        .get("x-request-id")
        .or_else(|| response.headers().get("x-trace-id"))
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let envelope: Value = response.json().map_err(|error| {
        anyhow::anyhow!("夸克接口响应无效（HTTP {status}）：{}", error.without_url())
    })?;
    if !status.is_success() || envelope["status"].as_i64() != Some(0) {
        bail!(
            "{}",
            cloud_api_error(status, path, &envelope, request_id.as_deref())
        );
    }
    Ok(envelope["data"].clone())
}

fn cloud_fid<'a>(value: &'a str, field: &str) -> Result<&'a str> {
    if value.trim().is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        bail!("{field}无效");
    }
    Ok(value)
}

fn relative_parent(path: &str) -> Option<&str> {
    path.rsplit_once('/')
        .map(|(parent, _)| parent)
        .filter(|parent| !parent.is_empty())
}

fn file_modified_ns(metadata: &fs::Metadata) -> Result<i64> {
    let nanos = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .context("文件修改时间早于 Unix 时间起点")?
        .as_nanos();
    i64::try_from(nanos).context("文件修改时间超出检查点范围")
}

fn sync_plan_key(
    account: &str,
    folder_name: &str,
    folder_fid: &str,
    roots: &[(i64, String, PathBuf)],
    excluded_dirs: &[String],
    excluded_paths: &[PathBuf],
) -> Result<String> {
    let mut roots_key = roots
        .iter()
        .map(|(id, _, path)| (*id, paths::norm(path)))
        .collect::<Vec<_>>();
    roots_key.sort();
    let mut excluded_dirs_key = excluded_dirs
        .iter()
        .map(|name| name.to_lowercase())
        .collect::<Vec<_>>();
    excluded_dirs_key.sort();
    let mut excluded_paths_key = excluded_paths
        .iter()
        .map(|path| paths::norm(path))
        .collect::<Vec<_>>();
    excluded_paths_key.sort();
    let payload = serde_json::to_vec(&json!({
        "account":account,
        "folderName":folder_name,
        "folderFid":folder_fid,
        "roots":roots_key,
        "excludedDirs":excluded_dirs_key,
        "excludedPaths":excluded_paths_key
    }))?;
    Ok(hex::encode(Sha256::digest(payload)))
}

fn load_checkpoints(app: &App, plan_key: &str) -> Result<CheckpointSnapshot> {
    let store = app.store.lock().unwrap();
    load_checkpoints_db(&store.db, plan_key)
}

fn load_checkpoints_db(db: &rusqlite::Connection, plan_key: &str) -> Result<CheckpointSnapshot> {
    let previous: Option<String> = db
        .query_row(
            "SELECT plan_key FROM cloud_sync_checkpoint_state WHERE id=1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if previous.as_deref() != Some(plan_key) {
        let tx = db.unchecked_transaction()?;
        tx.execute("DELETE FROM cloud_sync_checkpoints", [])?;
        tx.execute(
            "INSERT INTO cloud_sync_checkpoint_state(id,plan_key) VALUES(1,?1)
             ON CONFLICT(id) DO UPDATE SET plan_key=excluded.plan_key",
            [plan_key],
        )?;
        tx.commit()?;
    }
    let mut snapshot = CheckpointSnapshot::default();
    let mut statement = db.prepare(
        "SELECT kind,root_id,relative_path,source_size,modified_ns,remote_fid
         FROM cloud_sync_checkpoints",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<i64>>(3)?,
            row.get::<_, Option<i64>>(4)?,
            row.get::<_, Option<String>>(5)?,
        ))
    })?;
    for row in rows {
        let (kind, root_id, path, size, modified_ns, fid) = row?;
        match kind.as_str() {
            "directory" => {
                if let Some(fid) = fid.filter(|fid| !fid.is_empty()) {
                    snapshot.directories.insert((root_id, path), fid);
                }
            }
            "file" => {
                if let (Some(size), Some(modified_ns)) = (size, modified_ns) {
                    if let Ok(size) = u64::try_from(size) {
                        snapshot
                            .files
                            .insert((root_id, path), FileCheckpoint { size, modified_ns });
                    }
                }
            }
            _ => {}
        }
    }
    Ok(snapshot)
}

fn resumed_directory_count(
    current: &HashSet<(i64, String)>,
    checkpoints: &HashMap<(i64, String), String>,
    rematch: bool,
) -> usize {
    if rematch {
        0
    } else {
        current
            .iter()
            .filter(|key| checkpoints.contains_key(*key))
            .count()
    }
}

fn save_directory_checkpoint(
    app: &App,
    root_id: i64,
    relative_path: &str,
    remote_fid: &str,
) -> Result<()> {
    app.store.lock().unwrap().db.execute(
        "INSERT INTO cloud_sync_checkpoints(kind,root_id,relative_path,remote_fid)
         VALUES('directory',?1,?2,?3)
         ON CONFLICT(kind,root_id,relative_path) DO UPDATE SET
           source_size=NULL,modified_ns=NULL,remote_fid=excluded.remote_fid",
        params![root_id, relative_path, remote_fid],
    )?;
    Ok(())
}

fn save_file_checkpoint(
    app: &App,
    root_id: i64,
    relative_path: &str,
    checkpoint: FileCheckpoint,
) -> Result<()> {
    let size = i64::try_from(checkpoint.size).context("文件大小超出检查点范围")?;
    app.store.lock().unwrap().db.execute(
        "INSERT INTO cloud_sync_checkpoints(kind,root_id,relative_path,source_size,modified_ns)
         VALUES('file',?1,?2,?3,?4)
         ON CONFLICT(kind,root_id,relative_path) DO UPDATE SET
           source_size=excluded.source_size,modified_ns=excluded.modified_ns,remote_fid=NULL",
        params![root_id, relative_path, size, checkpoint.modified_ns],
    )?;
    Ok(())
}

fn prune_checkpoints(
    app: &App,
    snapshot: &CheckpointSnapshot,
    current_directories: &HashSet<(i64, String)>,
    current_files: &HashMap<(i64, String), FileCheckpoint>,
) -> Result<()> {
    let mut stale = snapshot
        .directories
        .keys()
        .filter(|key| !current_directories.contains(*key))
        .map(|(root_id, path)| ("directory", *root_id, path.clone()))
        .collect::<Vec<_>>();
    stale.extend(
        snapshot
            .files
            .iter()
            .filter(|(key, checkpoint)| current_files.get(*key) != Some(*checkpoint))
            .map(|((root_id, path), _)| ("file", *root_id, path.clone())),
    );
    if stale.is_empty() {
        return Ok(());
    }
    let mut store = app.store.lock().unwrap();
    let tx = store.db.transaction()?;
    {
        let mut delete = tx.prepare_cached(
            "DELETE FROM cloud_sync_checkpoints WHERE kind=?1 AND root_id=?2 AND relative_path=?3",
        )?;
        for (kind, root_id, path) in stale {
            delete.execute(params![kind, root_id, path])?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn clear_remote_checkpoints(app: &App) -> Result<()> {
    app.store
        .lock()
        .unwrap()
        .db
        .execute("DELETE FROM cloud_sync_checkpoints", [])?;
    Ok(())
}

fn stale_remote_directory(error: &anyhow::Error) -> bool {
    let message = format!("{error:#}").to_lowercase();
    message.contains("code=-21001")
        || message.contains("父目录不存在")
        || message.contains("目录不存在")
}

fn list_files_once(access: &str, device: &str, parent: &str, page: u64) -> Result<Value> {
    signed(
        "POST",
        "/open/v1/file/list",
        Some(access),
        Some(device),
        // This endpoint uses parent_fid; pdir_fid is silently ignored.
        Some(&json!({"parent_fid": parent, "page": page, "size": 100})),
    )
}

fn list_files(s: &Store, saved: &mut Value, parent: &str) -> Result<Value> {
    let access = saved["accessToken"].as_str().context("夸克令牌无效")?;
    let device = saved["deviceId"].as_str().unwrap_or("");
    match list_files_once(access, device, parent, 1) {
        Ok(data) => Ok(data),
        Err(error) if error.to_string().contains("Access Token无效") => {
            *saved = refresh_token(s, saved.clone(), true)
                .context("夸克访问令牌已失效，自动刷新失败，请重新授权")?;
            let access = saved["accessToken"].as_str().context("夸克令牌无效")?;
            let device = saved["deviceId"].as_str().unwrap_or("");
            list_files_once(access, device, parent, 1)
        }
        Err(error) => Err(error),
    }
}

fn list_all_files_with_refresh(
    saved: &mut Value,
    parent: &str,
    mut refresh: impl FnMut(&mut Value) -> Result<()>,
) -> Result<Vec<Value>> {
    let mut all = Vec::new();
    let mut previous_last_fid = String::new();
    for page in 1..=10_000u64 {
        let access = saved["accessToken"].as_str().context("夸克令牌无效")?;
        let device = saved["deviceId"].as_str().unwrap_or("");
        let response = match list_files_once(access, device, parent, page) {
            Ok(response) => response,
            Err(error) if error.to_string().contains("Access Token无效") => {
                refresh(saved)?;
                list_files_once(
                    saved["accessToken"].as_str().context("夸克令牌无效")?,
                    saved["deviceId"].as_str().unwrap_or(""),
                    parent,
                    page,
                )?
            }
            Err(error) => return Err(error),
        };
        let items = directory_items(&response, parent)?;
        let last_fid = items
            .last()
            .and_then(|item| item["fid"].as_str())
            .unwrap_or("");
        if page > 1 && !last_fid.is_empty() && last_fid == previous_last_fid {
            bail!("夸克目录分页重复，已停止读取以避免同步错误");
        }
        previous_last_fid = last_fid.to_string();
        let finished = response["last_page"].as_bool() == Some(true)
            || response["data"]["last_page"].as_bool() == Some(true)
            || items.len() < 100;
        all.extend(items);
        if finished {
            return Ok(all);
        }
    }
    bail!("夸克目录项目过多，分页读取超出安全上限")
}

fn list_all_files_app(app: &App, saved: &mut Value, parent: &str) -> Result<Vec<Value>> {
    list_all_files_with_refresh(saved, parent, |saved| {
        *saved = refresh_token_app(app, saved.clone(), true)?;
        Ok(())
    })
}

fn directory_items(data: &Value, parent: &str) -> Result<Vec<Value>> {
    for container in [data, &data["data"]] {
        for key in ["file_list", "list", "items"] {
            if let Some(items) = container[key].as_array() {
                // Quark re-encodes opaque FIDs in each response, so parent_fid
                // cannot be compared literally with the requested folder FID.
                return Ok(items
                    .iter()
                    .map(|item| normalized_file(item, parent))
                    .filter(|item| !item["fid"].as_str().unwrap_or("").is_empty())
                    .collect());
            }
        }
        // Quark omits file_list entirely for an empty final page.
        // Require that explicit marker so malformed responses still fail.
        if container["last_page"].as_bool() == Some(true)
            && ["file_list", "list", "items"]
                .iter()
                .all(|key| container.get(*key).is_none())
        {
            return Ok(Vec::new());
        }
    }
    bail!("夸克未返回有效的目录列表，请稍后重试")
}

fn quota_bytes(data: &Value, key: &str) -> Result<u64> {
    data[key]
        .as_u64()
        .or_else(|| data[key].as_str().and_then(|value| value.parse().ok()))
        .with_context(|| format!("夸克未返回有效的{key}容量"))
}

fn delete_fids_with_retry(
    fids: &[&str],
    delete_batch: &mut impl FnMut(&[&str]) -> Result<()>,
) -> Result<(usize, usize)> {
    if fids.is_empty() {
        return Ok((0, 0));
    }
    match delete_batch(fids) {
        Ok(()) => Ok((fids.len(), 0)),
        Err(error)
            if error.to_string().contains("code=-21001")
                || error.to_string().contains("文件找不到") =>
        {
            if fids.len() == 1 {
                return Ok((0, 1));
            }
            let middle = fids.len() / 2;
            let (left_deleted, left_missing) =
                delete_fids_with_retry(&fids[..middle], delete_batch)?;
            let (right_deleted, right_missing) =
                delete_fids_with_retry(&fids[middle..], delete_batch)?;
            Ok((left_deleted + right_deleted, left_missing + right_missing))
        }
        Err(error) => Err(error),
    }
}

fn normalized_file(item: &Value, parent: &str) -> Value {
    let fid = item["fid"]
        .as_str()
        .or_else(|| item["file_id"].as_str())
        .unwrap_or("");
    let name = item["filename"]
        .as_str()
        .or_else(|| item["file_name"].as_str())
        .or_else(|| item["name"].as_str())
        .unwrap_or("未命名");
    let is_folder = match api::num(item, "file_type", -1) {
        0 => true,
        1 => false,
        _ => {
            item["is_dir"].as_bool() == Some(true)
                || item["type"].as_str() == Some("folder")
                || item["type"].as_str() == Some("directory")
                || api::num(item, "category", -1) == 0
        }
    };
    json!({
        "fid": fid,
        "parentFid": parent,
        "name": name,
        "type": if is_folder { "folder" } else { "file" },
        "size": item["size"].as_u64().unwrap_or(0),
        "updatedAt": item["updated_at"].clone().as_i64().unwrap_or(0),
        "path": item["full_path"].as_str().unwrap_or(name)
    })
}

fn zip_version(version: &Path) -> Result<PathBuf> {
    let path = std::env::temp_dir().join(format!("homenas-cloud-{}.zip", uuid::Uuid::new_v4()));
    let result = (|| {
        let file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o600);
        for item in walkdir::WalkDir::new(version)
            .follow_links(false)
            .min_depth(1)
        {
            let item = item?;
            if crate::paths::reparse(item.path())? {
                bail!("备份版本包含链接，已拒绝上传");
            }
            let relative = item
                .path()
                .strip_prefix(version)?
                .to_string_lossy()
                .replace('\\', "/");
            if item.file_type().is_dir() {
                zip.add_directory(format!("{relative}/"), options)?;
            } else if item.file_type().is_file() {
                zip.start_file(relative, options)?;
                let mut source = fs::File::open(item.path())?;
                std::io::copy(&mut source, &mut zip)?;
            }
        }
        let file = zip.finish()?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Sha1PartState {
    part_offset: u64,
    words: [u32; 5],
}

fn upload_part_requests(size: u64, part_size: u64, states: &[Sha1PartState]) -> Result<Vec<Value>> {
    (0..size.div_ceil(part_size))
        .map(|index| {
            let offset = index * part_size;
            let actual_size = (size - offset).min(part_size);
            let mut part = json!({"part_number":index+1,"part_size":actual_size});
            if index > 0 {
                let state = states
                    .get(index as usize - 1)
                    .filter(|state| state.part_offset == offset)
                    .context("夸克缺少后续分片的 SHA-1 校验状态")?;
                part["parallel_sha1_ctx"] = json!({
                    "part_offset":state.part_offset,
                    "h":state.words
                });
            }
            Ok(part)
        })
        .collect()
}

fn upload_urls_request(
    task: &str,
    size: u64,
    part_size: u64,
    states: &[Sha1PartState],
) -> Result<Value> {
    Ok(json!({
        "task_id":task,
        "part_info_list":upload_part_requests(size, part_size, states)?
    }))
}

fn hash_file_with_part_states(
    file: &Path,
    expected_size: u64,
    part_size: u64,
) -> Result<(String, String, Vec<Sha1PartState>)> {
    if part_size == 0 || part_size % 64 != 0 {
        bail!("夸克返回的分片大小无法生成 SHA-1 校验状态");
    }
    let mut source = fs::File::open(file)?;
    let mut sha1 = Sha1::new();
    let mut md5 = md5::Context::new();
    let mut state = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut pending = Vec::with_capacity(64);
    let mut processed = 0u64;
    let mut read = 0u64;
    let mut states = Vec::new();
    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        read = read.saturating_add(count as u64);
        sha1.update(&buffer[..count]);
        md5.consume(&buffer[..count]);
        pending.extend_from_slice(&buffer[..count]);
        let full_len = pending.len() / 64 * 64;
        let mut cursor = 0;
        while cursor < full_len {
            let until_boundary = part_size - (processed % part_size);
            let segment_len = (full_len - cursor).min(until_boundary as usize);
            let blocks = pending[cursor..cursor + segment_len]
                .chunks_exact(64)
                .map(Block::<sha1::Sha1Core>::clone_from_slice)
                .collect::<Vec<_>>();
            sha1::compress(&mut state, &blocks);
            processed += segment_len as u64;
            cursor += segment_len;
            if processed < expected_size && processed % part_size == 0 {
                states.push(Sha1PartState {
                    part_offset: processed,
                    words: state,
                });
            }
        }
        pending.drain(..full_len);
    }
    let actual_size = processed.saturating_add(pending.len() as u64);
    if read != expected_size
        || actual_size != expected_size
        || source.metadata()?.len() != expected_size
    {
        bail!("计算上传校验值期间文件发生变化");
    }
    Ok((
        hex::encode(sha1.finalize()),
        format!("{:x}", md5.compute()),
        states,
    ))
}

fn upload_finish_request(task: &str, parts: &[Value]) -> Value {
    json!({"task_id":task,"part_info_list":parts})
}

fn upload_etag(value: &str) -> String {
    value.trim().to_string()
}

fn retryable_upload_status(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

fn retryable_upload_signature(status: reqwest::StatusCode, body: &str) -> bool {
    status == reqwest::StatusCode::FORBIDDEN && body.contains("SignatureDoesNotMatch")
}

fn retryable_upload_transport(error: &reqwest::Error) -> bool {
    retryable_upload_transport_parts(
        error.is_body(),
        error.is_timeout(),
        error.is_connect(),
        error.is_request(),
        &upload_transport_error_chain(error),
    )
}

fn retryable_upload_transport_parts(
    is_body: bool,
    is_timeout: bool,
    is_connect: bool,
    is_request: bool,
    error_chain: &str,
) -> bool {
    is_timeout
        || is_connect
        || is_request
        || (is_body
            && error_chain
                .to_ascii_lowercase()
                .contains("receiver is gone"))
}

fn upload_transport_category(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connection"
    } else if error.is_body() {
        "body_read"
    } else if error.is_request() {
        "request_send"
    } else {
        "other"
    }
}

fn upload_transport_error_chain(error: &reqwest::Error) -> String {
    let mut messages = Vec::new();
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    for _ in 0..4 {
        let Some(error) = current else { break };
        let message = safe_remote_text(&error.to_string(), 160);
        if !message.is_empty() && messages.last() != Some(&message) {
            messages.push(message);
        }
        current = error.source();
    }
    messages.join(" <- ").chars().take(480).collect()
}

fn upload_retry_delay(attempt: u8) -> std::time::Duration {
    std::time::Duration::from_secs(1u64 << attempt.saturating_sub(1).min(4))
}

fn oss_upload_client() -> Result<reqwest::blocking::Client> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .http1_only()
        .pool_max_idle_per_host(0)
        .redirect(reqwest::redirect::Policy::none());
    #[cfg(test)]
    if let Ok(proxy) = std::env::var("HOMENAS_LIVE_QUARK_UPLOAD_PROXY") {
        return Ok(builder.proxy(reqwest::Proxy::all(proxy)?).build()?);
    }
    builder = builder.no_proxy();
    Ok(builder.build()?)
}

fn upload_part_info(urls: &[Value], number: u64) -> Result<Value> {
    urls.iter()
        .find(|url| url["part_number"].as_u64() == Some(number))
        .cloned()
        .context("夸克上传分片地址不完整")
}

fn upload_finish_confirmed(response: &Value) -> bool {
    let finish = &response["finish"];
    finish.as_i64() == Some(1)
        || finish
            .as_str()
            .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        || finish.as_bool() == Some(true)
        || response["fid"].as_str().is_some_and(|fid| !fid.is_empty())
}

fn upload_finish_diagnostic(response: &Value) -> String {
    let fields = response
        .as_object()
        .map(|object| {
            let mut names = object
                .keys()
                .filter(|name| {
                    !name.is_empty()
                        && name.len() <= 40
                        && name
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
                })
                .take(20)
                .cloned()
                .collect::<Vec<_>>();
            names.sort();
            names.join(",")
        })
        .unwrap_or_default();
    let finish_type = match &response["finish"] {
        Value::Null => "missing",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    format!(
        "response_fields=[{fields}], finish_type={finish_type}, fid_present={}",
        response["fid"].as_str().is_some_and(|fid| !fid.is_empty())
    )
}

fn safe_upload_error_field(value: &str) -> String {
    let value = value.trim();
    if value.contains("https://")
        || value.contains("http://")
        || value.contains("uploadId=")
        || value.contains("Signature=")
    {
        return "[已省略敏感内容]".to_string();
    }
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(240)
        .collect()
}

fn upload_part_error(status: reqwest::StatusCode, request_id: Option<&str>, body: &str) -> String {
    #[derive(serde::Deserialize, Default)]
    struct OssError {
        #[serde(rename = "Code")]
        code: Option<String>,
        #[serde(rename = "Message")]
        message: Option<String>,
        #[serde(rename = "RequestId")]
        request_id: Option<String>,
        #[serde(rename = "StringToSign")]
        string_to_sign: Option<String>,
    }

    let parsed = quick_xml::de::from_str::<OssError>(body).unwrap_or_default();
    let signature_mismatch = parsed.code.as_deref() == Some("SignatureDoesNotMatch");
    let code = parsed.code.as_deref().map(safe_upload_error_field);
    let message = parsed.message.as_deref().map(safe_upload_error_field);
    let request_id = request_id
        .or(parsed.request_id.as_deref())
        .map(safe_upload_error_field);
    let mut details = vec![format!("HTTP {status}")];
    if let Some(code) = code {
        details.push(format!("code={code}"));
    }
    if let Some(request_id) = request_id {
        details.push(format!("request_id={request_id}"));
    }
    if let Some(message) = message {
        details.push(message);
    }
    if signature_mismatch
        && let Some(string_to_sign) = parsed
            .string_to_sign
            .as_deref()
            .filter(|value| value.starts_with("OSS4-HMAC-SHA256\n"))
    {
        details.push("oss_signature_format=OSS4".to_string());
        let mut lines = string_to_sign.lines();
        let _algorithm = lines.next();
        if let Some(timestamp) = lines.next() {
            details.push(format!(
                "oss_signed_time={}",
                safe_upload_error_field(timestamp)
            ));
        }
        if let Some(scope) = lines.next() {
            details.push(format!(
                "oss_credential_scope={}",
                safe_upload_error_field(scope)
            ));
        }
    }
    format!("夸克拒绝文件数据块上传（{}）", details.join(", "))
}

fn signature_field<'a>(info: &'a Value, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|name| info[*name].as_str())
}

fn oss_v4_date(http_date: &str) -> Option<String> {
    if http_date.len() == 16
        && http_date.as_bytes()[8] == b'T'
        && http_date.as_bytes()[15] == b'Z'
        && http_date
            .bytes()
            .enumerate()
            .all(|(index, byte)| matches!(index, 8 | 15) || byte.is_ascii_digit())
    {
        return Some(http_date.to_string());
    }
    chrono::DateTime::parse_from_rfc2822(http_date)
        .ok()
        .map(|date| {
            date.with_timezone(&chrono::Utc)
                .format("%Y%m%dT%H%M%SZ")
                .to_string()
        })
}

fn signature_info_fields(info: &Value) -> String {
    info.as_object()
        .map(|fields| {
            let mut names = fields.keys().cloned().collect::<Vec<_>>();
            names.sort();
            names.join(",")
        })
        .unwrap_or_default()
}

fn safe_auth_type(info: &Value) -> Option<String> {
    let value = signature_field(info, &["auth_type"])?;
    if value.is_empty()
        || value.len() > 40
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return None;
    }
    Some(value.to_string())
}

fn oss_authorization_diagnostic(signature: &str) -> String {
    let value = signature.trim();
    let Some((scheme, parameters)) = value.split_once(' ') else {
        return "authorization_format=opaque".to_string();
    };
    let format = match scheme {
        "OSS4-HMAC-SHA256" => "oss4",
        "OSS" => "oss_v1",
        _ => "other",
    };
    let fields = parameters
        .split(',')
        .filter_map(|field| field.trim().split_once('=').map(|(name, _)| name.trim()))
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 40
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
        .collect::<Vec<_>>();
    let additional_headers = parameters
        .split(',')
        .find_map(|field| field.trim().strip_prefix("AdditionalHeaders="))
        .map(|headers| {
            headers
                .split(';')
                .filter(|name| {
                    !name.is_empty()
                        && name.len() <= 80
                        && name
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                })
                .collect::<Vec<_>>()
                .join(";")
        })
        .unwrap_or_default();
    format!(
        "authorization_format={format}, authorization_fields=[{}], authorization_signed_headers=[{}]",
        fields.join(","),
        additional_headers
    )
}

fn oss_upload_request(
    client: &reqwest::blocking::Client,
    upload_url: url::Url,
    signature_info: &Value,
    part: &Value,
    response_date: Option<&str>,
) -> Result<reqwest::blocking::RequestBuilder> {
    let signature = signature_field(signature_info, &["signature"]).context("夸克分片签名缺失")?;
    let signed_date = signature_field(signature_info, &["date", "Date", "signed_date"])
        .or_else(|| signature_field(part, &["date", "Date", "signed_date"]))
        .or(response_date)
        .filter(|value| !value.trim().is_empty());
    let oss_date = signature_field(signature_info, &["x-oss-date", "x_oss_date"])
        .or_else(|| signature_field(part, &["x-oss-date", "x_oss_date"]))
        .and_then(oss_v4_date)
        .or_else(|| signed_date.and_then(oss_v4_date))
        .unwrap_or_else(|| chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string());
    let mut request = client
        .put(upload_url)
        .header("Authorization", signature)
        .header(
            "x-oss-content-sha256",
            signature_field(
                signature_info,
                &["x-oss-content-sha256", "x_oss_content_sha256"],
            )
            .or_else(|| signature_field(part, &["x-oss-content-sha256", "x_oss_content_sha256"]))
            .unwrap_or("UNSIGNED-PAYLOAD"),
        )
        .header("x-oss-date", oss_date);
    if let Some(value) = signature_field(
        signature_info,
        &["content_md5", "Content-MD5", "content-md5"],
    )
    .or_else(|| signature_field(part, &["content_md5", "Content-MD5", "content-md5"]))
    {
        request = request.header("content-md5", value);
    }
    if let Some(value) = signature_field(
        signature_info,
        &["content_type", "Content-Type", "content-type"],
    )
    .or_else(|| signature_field(part, &["content_type", "Content-Type", "content-type"]))
    {
        request = request.header(reqwest::header::CONTENT_TYPE, value);
    }
    Ok(request)
}

fn upload_file(
    app: &App,
    saved: &mut Value,
    file: &Path,
    name: &str,
    parent: &str,
    limiter: Arc<BandwidthLimiter>,
    mut progress: impl FnMut(u64, u64) -> Result<()>,
) -> Result<Value> {
    let size = fs::metadata(file)?.len();
    let device_id = saved["deviceId"].clone();
    let pre_body = json!({
        "file_name":name,"size":size,"sha1":"","md5":"","pdir_fid":parent,"hash_update":true,
        "same_path_file_reuse":true,"parallel_upload":true,"device_id":device_id,"device_name":DEVICE_NAME,"part_info_list":[]
    });
    let pre = signed_with_refresh(app, saved, "/open/v1/file/upload_pre", &pre_body)
        .context("夸克拒绝创建上传任务（upload_pre）")?;
    if pre["finish"].as_i64() == Some(1) {
        return Ok(json!({"fid":pre["fid"],"size":size}));
    }
    let task = pre["task_id"].as_str().context("夸克未返回上传任务编号")?;
    let part_size = if size == 0 {
        0
    } else {
        pre["part_size"]
            .as_u64()
            .filter(|n| *n > 0 && *n <= 128 * 1024 * 1024)
            .context("夸克返回的分片大小无效")?
    };
    let (sha1, md5, part_states) = if size == 0 {
        (
            hex::encode(Sha1::digest([])),
            format!("{:x}", md5::compute([])),
            Vec::new(),
        )
    } else {
        hash_file_with_part_states(file, size, part_size)?
    };
    let hashed = signed_with_refresh(
        app,
        saved,
        "/open/v1/file/update/hash",
        &json!({"task_id":task,"sha1":sha1,"md5":md5}),
    )
    .context("夸克拒绝提交文件校验信息（update/hash）")?;
    if hashed["finish"].as_i64() == Some(1) {
        return Ok(json!({"fid":hashed["fid"],"size":size}));
    }
    if size == 0 {
        let done = signed_with_refresh(
            app,
            saved,
            "/open/v1/file/upload_finish",
            &upload_finish_request(task, &[]),
        )
        .context("夸克拒绝完成空文件上传（upload_finish）")?;
        if !upload_finish_confirmed(&done) {
            bail!(
                "夸克未确认空文件上传完成（{}）",
                upload_finish_diagnostic(&done)
            );
        }
        return Ok(json!({"fid":done["fid"],"size":0}));
    }
    let count = size.div_ceil(part_size);
    if count == 0 || count > 100_000 {
        bail!("单个夸克文件的传输分段数量超出限制");
    }
    let urls_request = upload_urls_request(task, size, part_size, &part_states)?;
    let (urls, signing_date) =
        signed_with_refresh_date(app, saved, "/open/v1/file/get_upload_urls", &urls_request)
            .context("夸克拒绝申请文件上传地址（get_upload_urls）")?;
    let mut urls = urls["upload_urls"]
        .as_array()
        .context("夸克未返回上传地址")?
        .clone();
    let mut signing_date = signing_date;
    let mut upload_hosts = urls
        .iter()
        .filter_map(|part| part["upload_url"].as_str())
        .map(url::Url::parse)
        .collect::<std::result::Result<HashSet<_>, _>>()?;
    let mut upload_hosts = upload_hosts
        .drain()
        .filter_map(|url| url.host_str().map(str::to_string))
        .collect::<Vec<_>>();
    upload_hosts.sort_unstable();
    let upload_hosts = upload_hosts.join(",");
    let client = oss_upload_client()?;
    let max_attempts = UPLOAD_PART_MAX_ATTEMPTS;
    let mut etags = Vec::with_capacity(count as usize);
    let mut uploaded = 0u64;
    for number in 1..=count {
        let mut part = upload_part_info(&urls, number)?;
        let upload_url = url::Url::parse(part["upload_url"].as_str().context("夸克上传地址无效")?)?;
        if upload_url.scheme() != "https"
            || upload_url.host_str().is_none()
            || upload_url.username() != ""
            || upload_url.password().is_some()
        {
            bail!("夸克返回了不安全的上传地址");
        }
        let length = (size - (number - 1) * part_size).min(part_size);
        let mut response = None;
        for attempt in 1..=max_attempts {
            let upload_url =
                url::Url::parse(part["upload_url"].as_str().context("夸克上传地址无效")?)?;
            let mut source = fs::File::open(file)?;
            source.seek(SeekFrom::Start((number - 1) * part_size))?;
            let body = reqwest::blocking::Body::sized(
                ThrottledReader {
                    file: source,
                    limiter: limiter.clone(),
                },
                length,
            );
            let result = oss_upload_request(
                &client,
                upload_url,
                &part["signature_info"],
                &part,
                signing_date.as_deref(),
            )?
            .body(body)
            .send();
            match result {
                Ok(value) if value.status().is_success() => {
                    response = Some(value);
                    break;
                }
                Ok(value) if retryable_upload_status(value.status()) && attempt < max_attempts => {
                    std::thread::sleep(upload_retry_delay(attempt));
                    let (fresh, date) = signed_with_refresh_date(
                        app,
                        saved,
                        "/open/v1/file/get_upload_urls",
                        &urls_request,
                    )
                    .context("重试夸克分片前重新申请上传地址失败")?;
                    urls = fresh["upload_urls"]
                        .as_array()
                        .context("夸克重新申请后未返回上传地址")?
                        .clone();
                    part = upload_part_info(&urls, number)?;
                    signing_date = date;
                }
                Ok(value) if value.status() == reqwest::StatusCode::FORBIDDEN => {
                    let status = value.status();
                    let request_id = value
                        .headers()
                        .get("x-oss-request-id")
                        .or_else(|| value.headers().get("x-request-id"))
                        .and_then(|header| header.to_str().ok())
                        .map(str::to_string);
                    let mut body = String::new();
                    let _ = value.take(16 * 1024).read_to_string(&mut body);
                    if retryable_upload_signature(status, &body) && attempt < max_attempts {
                        std::thread::sleep(upload_retry_delay(attempt));
                        let (fresh, date) = signed_with_refresh_date(
                            app,
                            saved,
                            "/open/v1/file/get_upload_urls",
                            &urls_request,
                        )
                        .context("OSS 签名不匹配，重新申请上传地址失败")?;
                        urls = fresh["upload_urls"]
                            .as_array()
                            .context("重新申请上传地址后未返回分片地址")?
                            .clone();
                        part = upload_part_info(&urls, number)?;
                        signing_date = date;
                        continue;
                    }
                    if !retryable_upload_signature(status, &body) {
                        bail!(
                            "{}",
                            upload_part_error(status, request_id.as_deref(), &body)
                        );
                    }
                    let mut detail = upload_part_error(status, request_id.as_deref(), &body);
                    detail.push_str(&format!("，已尝试 {attempt} 次"));
                    detail.push_str(&format!(
                        ", signature_fields=[{}]",
                        signature_info_fields(&part["signature_info"])
                    ));
                    if let Some(signature) =
                        signature_field(&part["signature_info"], &["signature"])
                    {
                        detail.push_str(", ");
                        detail.push_str(&oss_authorization_diagnostic(signature));
                    }
                    if let Some(auth_type) = safe_auth_type(&part["signature_info"]) {
                        detail.push_str(&format!(", auth_type={auth_type}"));
                    }
                    bail!("{detail}");
                }
                Ok(value) => {
                    let status = value.status();
                    let request_id = value
                        .headers()
                        .get("x-oss-request-id")
                        .or_else(|| value.headers().get("x-request-id"))
                        .and_then(|header| header.to_str().ok())
                        .map(str::to_string);
                    let mut body = String::new();
                    let _ = value.take(16 * 1024).read_to_string(&mut body);
                    let mut detail = upload_part_error(status, request_id.as_deref(), &body);
                    if retryable_upload_status(status) {
                        detail.push_str(&format!("，已尝试 {attempt} 次"));
                    }
                    if body.contains("SignatureDoesNotMatch") {
                        detail.push_str(&format!(
                            ", signature_fields=[{}]",
                            signature_info_fields(&part["signature_info"])
                        ));
                        if let Some(signature) =
                            signature_field(&part["signature_info"], &["signature"])
                        {
                            detail.push_str(", ");
                            detail.push_str(&oss_authorization_diagnostic(signature));
                        }
                        if let Some(auth_type) = safe_auth_type(&part["signature_info"]) {
                            detail.push_str(&format!(", auth_type={auth_type}"));
                        }
                    }
                    bail!("{detail}");
                }
                Err(error) => {
                    let category = upload_transport_category(&error);
                    if retryable_upload_transport(&error) && attempt < max_attempts {
                        std::thread::sleep(upload_retry_delay(attempt));
                        let (fresh, date) = signed_with_refresh_date(
                            app,
                            saved,
                            "/open/v1/file/get_upload_urls",
                            &urls_request,
                        )
                        .context("重试夸克分片前重新申请上传地址失败")?;
                        urls = fresh["upload_urls"]
                            .as_array()
                            .context("夸克重新申请后未返回上传地址")?
                            .clone();
                        part = upload_part_info(&urls, number)?;
                        signing_date = date;
                        continue;
                    }
                    let error = error.without_url();
                    let detail = upload_transport_error_chain(&error);
                    let mut signature_diagnostic = String::new();
                    if let Some(signature) =
                        signature_field(&part["signature_info"], &["signature"])
                    {
                        signature_diagnostic = oss_authorization_diagnostic(signature);
                    }
                    let signature_fields = signature_info_fields(&part["signature_info"]);
                    let auth_type = safe_auth_type(&part["signature_info"])
                        .unwrap_or_else(|| "unknown".to_string());
                    bail!(
                        "上传夸克文件第 {number} 个数据块失败（已尝试 {attempt} 次，{category}）：{detail}，direct_upload_hosts=[{upload_hosts}]，proxy=disabled，signature_fields=[{signature_fields}]，auth_type={auth_type}，{signature_diagnostic}"
                    );
                }
            }
        }
        let response = response.context("夸克分片上传重试后仍未得到成功响应")?;
        let etag = response
            .headers()
            .get(reqwest::header::ETAG)
            .context("夸克上传响应缺少 ETag")?
            .to_str()?;
        let etag = upload_etag(etag);
        etags.push(json!({"part_number":number,"etag":etag}));
        uploaded += length as u64;
        progress(uploaded, size)?;
    }
    let done = signed_with_refresh(
        app,
        saved,
        "/open/v1/file/upload_finish",
        &upload_finish_request(task, &etags),
    )
    .context("夸克拒绝完成文件上传（upload_finish）")?;
    if !upload_finish_confirmed(&done) {
        bail!(
            "夸克未确认文件上传完成（{}）",
            upload_finish_diagnostic(&done)
        );
    }
    Ok(json!({"fid":done["fid"],"size":size}))
}

pub fn sync_backup(
    app: &App,
    job: &str,
    folder_name: &str,
    folder_fid: &str,
    bandwidth_kbps: u64,
    root_ids: &[Value],
    excluded_dirs: &[String],
    excluded_paths: &[PathBuf],
) -> Result<Value> {
    sync_backup_inner(
        app,
        job,
        folder_name,
        folder_fid,
        bandwidth_kbps,
        root_ids,
        excluded_dirs,
        excluded_paths,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn sync_backup_inner(
    app: &App,
    job: &str,
    folder_name: &str,
    folder_fid: &str,
    bandwidth_kbps: u64,
    root_ids: &[Value],
    excluded_dirs: &[String],
    excluded_paths: &[PathBuf],
    rematch_directories: bool,
) -> Result<Value> {
    if root_ids.is_empty() {
        bail!("请至少选择一个要同步到夸克的 NAS 目录");
    }
    app.cloud_bandwidth.set(bandwidth_kbps);
    let mut saved = {
        let s = app.store.lock().unwrap();
        token(&s)?.context("启用夸克同步前，请先在网盘页面连接夸克")?
    };
    saved = refresh_token_app(app, saved, false).context("刷新夸克授权失败")?;
    let access = saved["accessToken"]
        .as_str()
        .context("夸克令牌无效")?
        .to_string();
    let device = saved["deviceId"].as_str().unwrap_or("").to_string();
    let remote = if !folder_fid.is_empty() {
        cloud_fid(folder_fid, "备份目标目录编号")?.to_string()
    } else {
        let folders = list_all_files_app(app, &mut saved, "0").context("读取夸克网盘根目录失败")?;
        if let Some(folder) = folders
            .iter()
            .find(|item| item["type"] == "folder" && item["name"] == folder_name)
        {
            folder["fid"]
                .as_str()
                .context("夸克目录编号无效")?
                .to_string()
        } else {
            signed(
                "POST",
                "/open/v1/dir",
                Some(&access),
                Some(&device),
                Some(&json!({"dir_path":folder_name,"pdir_fid":"0"})),
            )
            .context("在夸克创建备份目录失败")?["fid"]
                .as_str()
                .context("夸克未返回备份目录编号")?
                .to_string()
        }
    };
    let mut roots = Vec::with_capacity(root_ids.len());
    {
        let store = app.store.lock().unwrap();
        for value in root_ids {
            let id = value.as_i64().context("夸克同步目录编号无效")?;
            let (name, path): (String, PathBuf) =
                store
                    .db
                    .query_row("SELECT name,path FROM roots WHERE id=?1", [id], |row| {
                        Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
                    })?;
            if !path.is_dir() {
                bail!("共享目录 {name} 不可用，无法同步到夸克");
            }
            roots.push((id, name, path));
        }
    }
    let plan_key = sync_plan_key(
        saved["userId"].as_str().unwrap_or(""),
        folder_name,
        folder_fid,
        &roots,
        excluded_dirs,
        excluded_paths,
    )?;
    let snapshot = load_checkpoints(app, &plan_key)?;
    let mut files = Vec::new();
    let mut directories = Vec::new();
    let mut total_bytes = 0u64;
    let protected = {
        let store = app.store.lock().unwrap();
        paths::protected_paths(&store)
    };
    for (root_id, name, root) in &roots {
        paths::name(name)?;
        let walker = walkdir::WalkDir::new(root)
            .follow_links(false)
            .min_depth(1)
            .into_iter()
            .filter_entry(|entry| {
                !protected
                    .iter()
                    .any(|path| paths::within(entry.path(), path))
                    && !excluded_paths
                        .iter()
                        .any(|path| paths::within(entry.path(), path))
                    && !entry.file_name().to_string_lossy().starts_with(".homenas-")
                    && !(entry.file_type().is_dir()
                        && excluded_directory(entry.file_name(), excluded_dirs))
                    && !paths::reparse(entry.path()).unwrap_or(true)
            });
        for entry in walker {
            let entry = entry?;
            if paths::reparse(entry.path())? {
                continue;
            }
            let relative = entry
                .path()
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            for component in relative.split('/') {
                paths::name(component)?;
            }
            if entry.file_type().is_dir() {
                directories.push((*root_id, name.clone(), root.clone(), relative));
            } else if entry.file_type().is_file() {
                let metadata = entry.metadata()?;
                let checkpoint = FileCheckpoint {
                    size: metadata.len(),
                    modified_ns: file_modified_ns(&metadata)?,
                };
                total_bytes = total_bytes.saturating_add(checkpoint.size);
                files.push((*root_id, name.clone(), root.clone(), relative, checkpoint));
            }
            if directories.len() + files.len() > 1_000_000 {
                bail!("单次夸克同步最多包含一百万项");
            }
        }
    }
    directories.sort_by(|left, right| {
        left.3
            .matches('/')
            .count()
            .cmp(&right.3.matches('/').count())
            .then_with(|| left.0.cmp(&right.0))
            .then_with(|| left.3.cmp(&right.3))
    });
    files.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.3.cmp(&right.3)));
    let current_directories = directories
        .iter()
        .map(|(root_id, _, _, relative)| (*root_id, relative.clone()))
        .collect::<HashSet<_>>();
    let current_files = files
        .iter()
        .map(|(root_id, _, _, relative, checkpoint)| ((*root_id, relative.clone()), *checkpoint))
        .collect::<HashMap<_, _>>();
    prune_checkpoints(app, &snapshot, &current_directories, &current_files)?;
    let resumed_folders = resumed_directory_count(
        &current_directories,
        &snapshot.directories,
        rematch_directories,
    );
    let mut completed_files = 0usize;
    let mut uploaded = 0u64;
    for (root_id, _, _, relative, checkpoint) in &files {
        if snapshot.files.get(&(*root_id, relative.clone())) == Some(checkpoint) {
            completed_files += 1;
            uploaded = uploaded.saturating_add(checkpoint.size);
        }
    }
    activity::work(
        &app.store.lock().unwrap(),
        job,
        "backup",
        "running",
        json!({"stage":"cloud_folders","message":if resumed_folders > 0 { format!("已恢复 {resumed_folders} 个夸克目录检查点") } else { "正在逐个检查夸克目录".to_string() },"folders":resumed_folders,"totalFolders":directories.len(),"files":completed_files,"totalFiles":files.len(),"bytes":uploaded,"totalBytes":total_bytes,"target":folder_name,"resumed":resumed_folders>0 || completed_files>0}),
    )?;

    let mut folder_ids: HashMap<(i64, String), String> = HashMap::new();
    let total_folders = directories.len();
    let mut checked_folders = resumed_folders;
    for (root_id, _, _, relative) in &directories {
        let key = (*root_id, relative.clone());
        let cached = (!rematch_directories)
            .then(|| snapshot.directories.get(&key))
            .flatten();
        let fid = if let Some(fid) = cached {
            folder_ids.insert(key, fid.clone());
            continue;
        } else {
            let parent = if let Some(parent_path) = relative_parent(relative) {
                folder_ids
                    .get(&(*root_id, parent_path.to_string()))
                    .map(String::as_str)
                    .context("夸克同步目录层级不完整")?
            } else {
                remote.as_str()
            };
            let name = relative
                .rsplit('/')
                .next()
                .filter(|part| !part.is_empty())
                .context("夸克同步目录名称无效")?;
            activity::work(
                &app.store.lock().unwrap(),
                job,
                "backup",
                "running",
                json!({"stage":"cloud_folders","message":format!("正在创建夸克目录 · {}/{}",checked_folders + 1,total_folders),"currentFolder":relative,"folders":checked_folders,"totalFolders":total_folders,"files":completed_files,"totalFiles":files.len(),"bytes":uploaded,"totalBytes":total_bytes,"target":folder_name,"resumed":resumed_folders>0 || completed_files>0}),
            )?;
            match create_remote_folder(app, &mut saved, parent, name) {
                Ok(fid) => {
                    save_directory_checkpoint(app, *root_id, relative, &fid)?;
                    fid
                }
                Err(error)
                    if !rematch_directories
                        && !snapshot.directories.is_empty()
                        && stale_remote_directory(&error) =>
                {
                    clear_remote_checkpoints(app)?;
                    return sync_backup_inner(
                        app,
                        job,
                        folder_name,
                        folder_fid,
                        bandwidth_kbps,
                        root_ids,
                        excluded_dirs,
                        excluded_paths,
                        true,
                    )
                    .context("夸克目录检查点失效，已重新匹配远端目录");
                }
                Err(error) => {
                    return Err(error).with_context(|| format!("在夸克创建目录失败：{relative}"));
                }
            }
        };
        folder_ids.insert(key, fid);
        checked_folders += 1;
        activity::work(
            &app.store.lock().unwrap(),
            job,
            "backup",
            "running",
            json!({"stage":"cloud_folders","message":format!("已检查夸克目录 · {}/{}",checked_folders,total_folders),"currentFolder":relative,"folders":checked_folders,"totalFolders":total_folders,"files":completed_files,"totalFiles":files.len(),"bytes":uploaded,"totalBytes":total_bytes,"target":folder_name,"resumed":resumed_folders>0 || completed_files>0}),
        )?;
    }

    let mut pending = Vec::new();
    for (root_id, _, root, relative, checkpoint) in &files {
        if snapshot.files.get(&(*root_id, relative.clone())) == Some(checkpoint) {
            continue;
        }
        let parent = if let Some(parent_path) = relative_parent(relative) {
            folder_ids
                .get(&(*root_id, parent_path.to_string()))
                .context("夸克同步文件的父目录缺失")?
                .clone()
        } else {
            remote.clone()
        };
        let source = relative
            .split('/')
            .fold(root.clone(), |path, component| path.join(component));
        let name = relative
            .rsplit('/')
            .next()
            .context("同步文件名无效")?
            .to_string();
        pending.push(CloudUploadTask {
            root_id: *root_id,
            source,
            relative: relative.clone(),
            name,
            parent,
            checkpoint: *checkpoint,
        });
    }

    let cancelled = std::sync::atomic::AtomicBool::new(false);
    let next_task = AtomicU64::new(0);
    let completed_files = std::sync::atomic::AtomicU64::new(completed_files as u64);
    let progress_bytes = AtomicU64::new(uploaded);
    let first_error = Mutex::new(None::<anyhow::Error>);
    let last_progress_write = Mutex::new(std::time::Instant::now());
    let concurrency = app.cloud_upload_concurrency.clone();
    let saved_template = saved.clone();
    let resumed = resumed_folders > 0 || uploaded > 0;

    std::thread::scope(|scope| -> Result<()> {
        let mut workers = Vec::with_capacity(MAX_UPLOAD_CONCURRENCY);
        for _ in 0..MAX_UPLOAD_CONCURRENCY {
            workers.push(scope.spawn(|| -> Result<()> {
                let mut saved = saved_template.clone();
                loop {
                    if cancelled.load(AtomicOrdering::Acquire) {
                        break;
                    }
                    let Some(_slot) = concurrency.acquire(&cancelled) else {
                        break;
                    };
                    let index = next_task.fetch_add(1, AtomicOrdering::AcqRel) as usize;
                    let Some(task) = pending.get(index) else {
                        break;
                    };
                    let task = task;
                    let failure = (|| -> Result<()> {
                        let before = fs::metadata(&task.source)?;
                        let before_checkpoint = FileCheckpoint {
                            size: before.len(),
                            modified_ns: file_modified_ns(&before)?,
                        };
                        if before_checkpoint != task.checkpoint {
                            bail!("同步期间文件发生变化：{}", task.relative);
                        }

                        activity::work(
                            &app.store.lock().unwrap(),
                            job,
                            "backup",
                            "running",
                            json!({"stage":"cloud_upload","message":format!("正在同步文件 · {}",task.relative),"currentFile":task.relative,"activeUploads":concurrency.active(),"uploadConcurrency":concurrency.current(),"files":completed_files.load(AtomicOrdering::Acquire),"totalFiles":files.len(),"bytes":progress_bytes.load(AtomicOrdering::Acquire),"totalBytes":total_bytes,"target":folder_name,"resumed":resumed}),
                        )?;

                        let mut last_file_bytes = 0u64;
                        upload_file(
                            app,
                            &mut saved,
                            &task.source,
                            &task.name,
                            &task.parent,
                            app.cloud_bandwidth.clone(),
                            |current_file_bytes, _| {
                                let displayed_file_bytes = last_file_bytes.max(current_file_bytes);
                                let delta = displayed_file_bytes - last_file_bytes;
                                last_file_bytes = displayed_file_bytes;
                                progress_bytes.fetch_add(delta, AtomicOrdering::AcqRel);
                                let mut last_write = last_progress_write.lock().unwrap();
                                if last_write.elapsed() >= std::time::Duration::from_millis(250) {
                                    *last_write = std::time::Instant::now();
                                    activity::work(
                                        &app.store.lock().unwrap(),
                                        job,
                                        "backup",
                                        "running",
                                        json!({"stage":"cloud_upload","message":format!("正在同步文件 · {}",task.relative),"currentFile":task.relative,"activeUploads":concurrency.active(),"uploadConcurrency":concurrency.current(),"files":completed_files.load(AtomicOrdering::Acquire),"totalFiles":files.len(),"bytes":progress_bytes.load(AtomicOrdering::Acquire),"totalBytes":total_bytes,"target":folder_name,"resumed":resumed}),
                                    )?;
                                }
                                Ok(())
                            },
                        )?;

                        let after = fs::metadata(&task.source)?;
                        let after_checkpoint = FileCheckpoint {
                            size: after.len(),
                            modified_ns: file_modified_ns(&after)?,
                        };
                        if after_checkpoint != task.checkpoint {
                            bail!("同步期间文件发生变化：{}", task.relative);
                        }
                        save_file_checkpoint(app, task.root_id, &task.relative, task.checkpoint)?;
                        completed_files.fetch_add(1, AtomicOrdering::AcqRel);
                        activity::work(
                            &app.store.lock().unwrap(),
                            job,
                            "backup",
                            "running",
                            json!({"stage":"cloud_upload","message":format!("已同步文件 · {}",task.relative),"currentFile":task.relative,"activeUploads":concurrency.active(),"uploadConcurrency":concurrency.current(),"files":completed_files.load(AtomicOrdering::Acquire),"totalFiles":files.len(),"bytes":progress_bytes.load(AtomicOrdering::Acquire),"totalBytes":total_bytes,"target":folder_name,"resumed":resumed}),
                        )?;
                        Ok(())
                    })();
                    if let Err(error) = failure {
                        let mut first = first_error.lock().unwrap();
                        if first.is_none() {
                            *first = Some(error.context(format!("同步文件失败：{}", task.relative)));
                        }
                        cancelled.store(true, AtomicOrdering::Release);
                        concurrency.wake_all();
                        break;
                    }
                }
                Ok(())
            }));
        }
        for worker in workers {
            if worker.join().is_err() {
                cancelled.store(true, AtomicOrdering::Release);
                concurrency.wake_all();
                let mut first = first_error.lock().unwrap();
                if first.is_none() {
                    *first = Some(anyhow::anyhow!("夸克同步上传线程异常退出"));
                }
            }
        }
        Ok(())
    })?;

    if let Some(error) = first_error.into_inner().unwrap() {
        if !rematch_directories
            && !snapshot.directories.is_empty()
            && stale_remote_directory(&error)
        {
            clear_remote_checkpoints(app)?;
            return sync_backup_inner(
                app,
                job,
                folder_name,
                folder_fid,
                bandwidth_kbps,
                root_ids,
                excluded_dirs,
                excluded_paths,
                true,
            )
            .context("夸克目录检查点失效，已重新匹配远端目录");
        }
        return Err(error);
    }
    let completed_files = completed_files.load(AtomicOrdering::Acquire) as usize;
    let uploaded = progress_bytes.load(AtomicOrdering::Acquire);
    Ok(
        json!({"message":"NAS 文件和目录已同步到夸克","files":completed_files,"bytes":uploaded,"target":folder_name}),
    )
}

fn create_remote_folder(app: &App, saved: &mut Value, parent: &str, name: &str) -> Result<String> {
    let folder = signed_with_refresh(
        app,
        saved,
        "/open/v1/dir",
        &create_remote_folder_request(parent, name),
    )?;
    folder["fid"]
        .as_str()
        .filter(|fid| !fid.is_empty())
        .map(str::to_string)
        .context("夸克未返回新目录编号")
}

fn create_remote_folder_request(parent: &str, name: &str) -> Value {
    json!({"dir_path":name,"pdir_fid":parent})
}

fn launch_backup(app: &Arc<App>, version: PathBuf, mut saved: Value) -> Result<String> {
    if app.work_busy.swap(true, Ordering::AcqRel) {
        bail!("409:已有备份、恢复或网盘上传任务执行中");
    }
    let id = uuid::Uuid::new_v4().to_string();
    if let Err(error) = activity::work(
        &app.store.lock().unwrap(),
        &id,
        "cloud_backup",
        "queued",
        json!({"message":"等待上传"}),
    ) {
        app.work_busy.store(false, Ordering::Release);
        return Err(error);
    }
    let worker = app.clone();
    let job = id.clone();
    std::thread::spawn(move || {
        let _busy = CloudBusy(worker.clone());
        let result = (|| {
            let zipped = zip_version(&version)?;
            let outcome = (|| {
                let folder = signed_with_refresh(
                    &worker,
                    &mut saved,
                    "/open/v1/dir",
                    &json!({"dir_path":"HomeNAS-Backups","pdir_fid":"0"}),
                )?;
                let remote = folder["fid"].as_str().context("夸克未返回备份目录编号")?;
                let name = format!(
                    "HomeNAS-Backup-{}.zip",
                    version.file_name().unwrap_or_default().to_string_lossy()
                );
                let uploaded = upload_file(
                    &worker,
                    &mut saved,
                    &zipped,
                    &name,
                    remote,
                    Arc::new(BandwidthLimiter::new(0)),
                    |_, _| Ok(()),
                )?;
                Ok::<Value, anyhow::Error>(
                    json!({"message":"备份版本已上传至夸克","fileName":name,"fid":uploaded["fid"],"bytes":uploaded["size"]}),
                )
            })();
            let _ = fs::remove_file(zipped);
            outcome
        })();
        let store = worker.store.lock().unwrap();
        match result {
            Ok(detail) => {
                let _ = activity::work(&store, &job, "cloud_backup", "complete", detail);
            }
            Err(error) => {
                tracing::warn!("cloud backup {job}: {error:#}");
                let error_detail: String = format!("{error:#}").chars().take(1200).collect();
                let _ = activity::work(
                    &store,
                    &job,
                    "cloud_backup",
                    "failed",
                    json!({"message":error.to_string(),"errorDetail":error_detail}),
                );
            }
        }
    });
    Ok(id)
}

fn exchange_agent_code(s: &Store, code: &str) -> Result<()> {
    let code = code.trim();
    if code.is_empty() || code.chars().count() > 256 || code.chars().any(|c| c.is_control()) {
        bail!("授权码无效");
    }
    let data = signed_get(
        "/agent/v1/oauth/agent_auth_code",
        &[("agent_auth_code", code)],
    )?;
    let mut value = json!({
        "accessToken":data["access_token"],
        "refreshToken":data["refresh_token"],
        "deviceId":data["device_id"],
        "userId":data["user_id"],
        "expiresAt":Value::Null
    });
    if let Some(expires) = token_expiry(&data) {
        value["expiresAt"] = json!(expires);
    }
    if value["accessToken"].as_str().is_none() || value["refreshToken"].as_str().is_none() {
        bail!("夸克令牌响应无效");
    }
    save_token(s, &value)?;
    store::set_setting(s, "quarkAuthorize", &Value::Null)?;
    Ok(())
}

struct CloudBusy(Arc<App>);
impl Drop for CloudBusy {
    fn drop(&mut self) {
        self.0.work_busy.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert_test_checkpoints(db: &rusqlite::Connection) {
        db.execute(
            "INSERT INTO cloud_sync_checkpoints(kind,root_id,relative_path,remote_fid)
             VALUES('directory',1,'Photos/2026','remote-folder-1')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO cloud_sync_checkpoints(kind,root_id,relative_path,source_size,modified_ns)
             VALUES('file',1,'Photos/2026/a.jpg',123,456)",
            [],
        )
        .unwrap();
    }

    #[test]
    fn sync_checkpoints_survive_database_reopen_and_plan_changes_clear_them() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("checkpoints.sqlite");
        {
            let db = rusqlite::Connection::open(&path).unwrap();
            initialize(&db).unwrap();
            load_checkpoints_db(&db, "plan-a").unwrap();
            insert_test_checkpoints(&db);
            let restored = load_checkpoints_db(&db, "plan-a").unwrap();
            assert_eq!(
                restored.directories.get(&(1, "Photos/2026".into())),
                Some(&"remote-folder-1".to_string())
            );
            assert_eq!(
                restored.files.get(&(1, "Photos/2026/a.jpg".into())),
                Some(&FileCheckpoint {
                    size: 123,
                    modified_ns: 456
                })
            );
        }
        let db = rusqlite::Connection::open(&path).unwrap();
        initialize(&db).unwrap();
        let restored = load_checkpoints_db(&db, "plan-a").unwrap();
        assert_eq!(restored.directories.len(), 1);
        assert_eq!(restored.files.len(), 1);
        let reset = load_checkpoints_db(&db, "plan-b").unwrap();
        assert!(reset.directories.is_empty());
        assert!(reset.files.is_empty());
    }

    #[test]
    fn remote_directory_rematch_clears_directory_and_file_checkpoints() -> Result<()> {
        let fixture = crate::test_support::Fixture::new()?;
        {
            let store = fixture.app.store.lock().unwrap();
            insert_test_checkpoints(&store.db);
        }
        clear_remote_checkpoints(&fixture.app)?;
        let store = fixture.app.store.lock().unwrap();
        let count: i64 =
            store
                .db
                .query_row("SELECT count(*) FROM cloud_sync_checkpoints", [], |row| {
                    row.get(0)
                })?;
        assert_eq!(count, 0);
        Ok(())
    }

    #[test]
    fn sync_plan_key_tracks_target_roots_and_exclusions_only() {
        let roots = vec![(1, "Photos".to_string(), PathBuf::from("C:/nas/photos"))];
        let base = sync_plan_key(
            "user",
            "NAS Sync",
            "fid-a",
            &roots,
            &["node_modules".into()],
            &[],
        )
        .unwrap();
        let same = sync_plan_key(
            "user",
            "NAS Sync",
            "fid-a",
            &roots,
            &["NODE_MODULES".into()],
            &[],
        )
        .unwrap();
        assert_eq!(base, same);
        assert_ne!(
            base,
            sync_plan_key(
                "user",
                "Other",
                "fid-a",
                &roots,
                &["node_modules".into()],
                &[]
            )
            .unwrap()
        );
        assert_ne!(
            base,
            sync_plan_key(
                "user",
                "NAS Sync",
                "fid-b",
                &roots,
                &["node_modules".into()],
                &[]
            )
            .unwrap()
        );
        assert_ne!(
            base,
            sync_plan_key("user", "NAS Sync", "fid-a", &roots, &[".git".into()], &[]).unwrap()
        );
        assert_ne!(
            base,
            sync_plan_key(
                "user",
                "NAS Sync",
                "fid-a",
                &[(1, "Photos".to_string(), PathBuf::from("C:/nas/other"))],
                &["node_modules".into()],
                &[]
            )
            .unwrap()
        );
        assert_ne!(
            base,
            sync_plan_key(
                "user",
                "NAS Sync",
                "fid-a",
                &roots,
                &["node_modules".into()],
                &[PathBuf::from("C:/nas/photos/private")]
            )
            .unwrap()
        );
    }

    #[test]
    fn stale_directory_errors_are_recognized_for_rematching() {
        assert!(stale_remote_directory(&anyhow::anyhow!(
            "HTTP 404 code=-21001: 文件找不到"
        )));
        assert!(stale_remote_directory(&anyhow::anyhow!("夸克目录不存在")));
        assert!(!stale_remote_directory(&anyhow::anyhow!(
            "上传分片参数错误"
        )));
    }

    #[test]
    fn expired_access_token_errors_trigger_refresh() {
        assert!(access_token_expired(&anyhow::anyhow!(
            "code=11001: 长效Access Token过期，需触发刷新"
        )));
        assert!(access_token_expired(&anyhow::anyhow!(
            "Access Token expired"
        )));
        assert!(!access_token_expired(&anyhow::anyhow!("上传分片参数无效")));
    }

    #[test]
    fn changed_file_size_or_mtime_does_not_match_completed_checkpoint() {
        let saved = FileCheckpoint {
            size: 123,
            modified_ns: 456,
        };
        assert_eq!(
            saved,
            FileCheckpoint {
                size: 123,
                modified_ns: 456
            }
        );
        assert_ne!(
            saved,
            FileCheckpoint {
                size: 124,
                modified_ns: 456
            }
        );
        assert_ne!(
            saved,
            FileCheckpoint {
                size: 123,
                modified_ns: 457
            }
        );
    }

    #[test]
    fn quark_directory_creation_request_is_scoped_to_parent_and_name() {
        assert_eq!(
            create_remote_folder_request("parent-fid", "6号虾煌"),
            json!({"dir_path":"6号虾煌","pdir_fid":"parent-fid"})
        );
    }

    #[test]
    fn cloud_sync_excludes_selected_directory_names_case_insensitively() {
        let excluded = vec![".git".to_string(), "node_modules".to_string()];
        assert!(excluded_directory(std::ffi::OsStr::new(".GIT"), &excluded));
        assert!(excluded_directory(
            std::ffi::OsStr::new("node_modules"),
            &excluded
        ));
        assert!(!excluded_directory(
            std::ffi::OsStr::new(".gitignore"),
            &excluded
        ));
        assert!(!excluded_directory(std::ffi::OsStr::new(".git"), &[]));
    }

    #[test]
    fn cloud_sync_places_root_contents_in_the_selected_remote_folder() {
        assert_eq!(relative_parent("photo.jpg"), None);
        assert_eq!(relative_parent("Albums/photo.jpg"), Some("Albums"));
        assert_eq!(
            relative_parent("Albums/2026/photo.jpg"),
            Some("Albums/2026")
        );
    }

    #[test]
    fn resumed_directory_progress_uses_only_current_matching_checkpoints() {
        let current = HashSet::from([
            (1, "Photos".to_string()),
            (1, "Photos/2026".to_string()),
            (1, "New".to_string()),
        ]);
        let checkpoints = HashMap::from([
            ((1, "Photos".to_string()), "fid-1".to_string()),
            ((1, "Photos/2026".to_string()), "fid-2".to_string()),
            ((1, "Deleted".to_string()), "fid-old".to_string()),
        ]);

        assert_eq!(resumed_directory_count(&current, &checkpoints, false), 2);
        assert_eq!(resumed_directory_count(&current, &checkpoints, true), 0);
    }

    #[test]
    fn quota_bytes_accepts_numeric_and_string_values() {
        assert_eq!(quota_bytes(&json!({"used":1024}), "used").unwrap(), 1024);
        assert_eq!(
            quota_bytes(&json!({"capacity":"4096"}), "capacity").unwrap(),
            4096
        );
        assert!(quota_bytes(&json!({"used":"unknown"}), "used").is_err());
    }

    #[test]
    fn delete_batch_retries_valid_items_when_one_fid_is_stale() {
        let mut calls = Vec::new();
        let mut delete = |fids: &[&str]| {
            calls.push(
                fids.iter()
                    .map(|fid| (*fid).to_string())
                    .collect::<Vec<_>>(),
            );
            if fids.contains(&"missing") {
                bail!(
                    "夸克接口 /open/v1/file/delete 请求失败（HTTP 404, code=-21001）：文件找不到"
                );
            }
            Ok(())
        };
        let (deleted, missing) =
            delete_fids_with_retry(&["a", "missing", "b", "c"], &mut delete).unwrap();
        assert_eq!((deleted, missing), (3, 1));
        assert!(calls.len() > 1);
        assert!(calls.iter().any(|batch| batch == &["a"]));
        assert!(calls.iter().any(|batch| batch == &["b", "c"]));
    }

    #[test]
    fn cloud_fids_preserve_provider_identifiers_without_path_assumptions() {
        for fid in ["0", "cloud", "fid_abc-123", "folder:cloud.v2"] {
            assert_eq!(cloud_fid(fid, "目录编号").unwrap(), fid);
        }
        assert!(cloud_fid("", "目录编号").is_err());
        assert!(cloud_fid("   ", "目录编号").is_err());
        assert!(cloud_fid("folder\nnext", "目录编号").is_err());
        assert!(cloud_fid(&"x".repeat(513), "目录编号").is_err());
    }

    #[test]
    fn token_expiry_accepts_quark_field_names_and_timestamp_units() {
        assert_eq!(
            token_expiry(&json!({"expiresAt":1_795_537_591_617_i64})),
            Some(1_795_537_591_617_i64)
        );
        assert_eq!(
            token_expiry(&json!({"access_token_expires_at":1_795_537_591_617_i64})),
            Some(1_795_537_591_617_i64)
        );
        assert_eq!(
            token_expiry(&json!({"access_token_expired_at":"1795537591"})),
            Some(1_795_537_591_000_i64)
        );
        assert!(token_expiry(&json!({"expires_in":3600})).unwrap() > crate::activity::now());
        assert_eq!(token_expiry(&json!({})), None);
    }

    #[test]
    fn directory_response_accepts_reencoded_parent_and_string_file_types() {
        // The wire response encodes the same parent differently from the request.
        // category can describe the folder's content rather than its entry type.
        let response = json!({"file_list": [
            {"fid":"opaque-child-folder", "parent_fid":"reencoded-parent",
             "filename":"nested", "file_type":"0", "category":6},
            {"fid":"opaque-child-file", "parent_fid":"another-parent-encoding",
             "filename":"photo.jpg", "file_type":"1", "category":3, "size":42},
            {"fid":"numeric-folder", "filename":"folder", "file_type":0},
            {"fid":"explicit-file", "filename":"file", "file_type":1, "category":0}
        ]});
        let items = directory_items(&response, "requested-parent").unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(items[0]["type"], "folder");
        assert_eq!(items[1]["type"], "file");
        assert_eq!(items[1]["size"], 42);
        assert_eq!(items[2]["type"], "folder");
        assert_eq!(items[3]["type"], "file");
        assert!(
            items
                .iter()
                .all(|item| item["parentFid"] == "requested-parent")
        );
        assert_eq!(items[0]["fid"], "opaque-child-folder");
    }

    #[test]
    fn empty_directory_is_distinct_from_missing_or_invalid_listing() {
        assert!(
            directory_items(&json!({"file_list":[]}), "empty-folder")
                .unwrap()
                .is_empty()
        );
        assert!(
            directory_items(&json!({"data":{"list":[]}}), "empty-folder")
                .unwrap()
                .is_empty()
        );
        // Captured response data from Quark's real empty cloud directory.
        assert!(
            directory_items(&json!({"last_page":true}), "empty-folder")
                .unwrap()
                .is_empty()
        );
        assert!(
            directory_items(&json!({"data":{"last_page":true}}), "empty-folder")
                .unwrap()
                .is_empty()
        );
        assert!(directory_items(&json!({}), "folder").is_err());
        assert!(directory_items(&json!({"last_page":false}), "folder").is_err());
        assert!(directory_items(&json!({"last_page":"true"}), "folder").is_err());
        assert!(directory_items(&json!({"file_list":null}), "folder").is_err());
        assert!(directory_items(&json!({"file_list":null,"last_page":true}), "folder").is_err());
        assert!(directory_items(&json!({"file_list":{},"last_page":true}), "folder").is_err());
    }

    #[test]
    fn backup_archive_keeps_the_complete_version_layout() {
        let root = tempfile::tempdir().unwrap();
        let version = root.path().join("version");
        fs::create_dir_all(version.join("blobs")).unwrap();
        fs::write(version.join("header.json"), b"header").unwrap();
        fs::write(version.join("manifest.bin"), b"manifest").unwrap();
        fs::write(version.join("blobs/a"), b"payload").unwrap();
        let archive = zip_version(&version).unwrap();
        let file = fs::File::open(&archive).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();
        assert_eq!(zip.len(), 4);
        assert!(zip.by_name("header.json").is_ok());
        assert!(zip.by_name("manifest.bin").is_ok());
        assert!(zip.by_name("blobs/a").is_ok());
        let _ = fs::remove_file(archive);
    }

    #[test]
    fn upload_url_request_uses_actual_size_for_each_file_part() {
        let states = [Sha1PartState {
            part_offset: 16 * 1024 * 1024,
            words: [1, 2, 3, 4, 5],
        }];
        assert_eq!(
            upload_urls_request("task-123", 20 * 1024 * 1024, 16 * 1024 * 1024, &states).unwrap(),
            json!({"task_id":"task-123","part_info_list":[{"part_number":1,"part_size":16777216},{"part_number":2,"part_size":4194304,"parallel_sha1_ctx":{"part_offset":16777216,"h":[1,2,3,4,5]}}]})
        );
        assert_eq!(
            upload_urls_request("task-123", 1024, 16 * 1024 * 1024, &[]).unwrap(),
            json!({"task_id":"task-123","part_info_list":[{"part_number":1,"part_size":1024}]})
        );
    }

    #[test]
    fn upload_hashing_captures_sha1_states_at_part_boundaries() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("payload");
        let contents = (0..200).map(|byte| (byte * 17) as u8).collect::<Vec<_>>();
        fs::write(&path, &contents).unwrap();

        let (sha1, md5, states) =
            hash_file_with_part_states(&path, contents.len() as u64, 64).unwrap();
        assert_eq!(sha1, hex::encode(Sha1::digest(&contents)));
        assert_eq!(md5, format!("{:x}", md5::compute(&contents)));
        assert_eq!(states.len(), 3);
        assert_eq!(states[0].part_offset, 64);
        assert_eq!(states[1].part_offset, 128);
        assert_eq!(states[2].part_offset, 192);

        let mut expected = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
        let blocks = contents[..64]
            .chunks_exact(64)
            .map(Block::<sha1::Sha1Core>::clone_from_slice)
            .collect::<Vec<_>>();
        sha1::compress(&mut expected, &blocks);
        assert_eq!(states[0].words, expected);
    }

    #[test]
    #[ignore = "requires a copied local HomeNAS profile and a real Quark account"]
    fn live_quark_multipart_upload_download_roundtrip() -> Result<()> {
        let source_profile = PathBuf::from(std::env::var("HOMENAS_LIVE_QUARK_PROFILE")?);
        let source_file = PathBuf::from(std::env::var("HOMENAS_LIVE_QUARK_FILE")?);
        let source_config: store::Config =
            serde_json::from_slice(&fs::read(source_profile.join("locations.json"))?)?;
        let temp = tempfile::tempdir()?;
        let test_profile = temp.path().join("profile");
        let mut test_config = source_config.clone();
        test_config.database_dir = test_profile.join("database");
        test_config.thumbnail_dir = test_profile.join("thumbnails");
        test_config.cache_dir = test_profile.join("cache");
        test_config.notes_dir = test_profile.join("notes");
        test_config.port = 0;
        test_config.lan = false;
        test_config.autostart = false;
        test_config.dav_enabled = false;
        test_config.dav_read_only = false;
        test_config.dav_port = 0;
        for directory in [
            &test_config.database_dir,
            &test_config.thumbnail_dir,
            &test_config.cache_dir,
            &test_config.notes_dir,
        ] {
            fs::create_dir_all(directory)?;
        }
        fs::write(
            test_profile.join("locations.json"),
            serde_json::to_vec_pretty(&test_config)?,
        )?;
        let source_db = rusqlite::Connection::open_with_flags(
            source_config.database_dir.join("homenas-rust.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        source_db.backup(
            "main",
            test_config.database_dir.join("homenas-rust.sqlite"),
            None::<fn(rusqlite::backup::Progress)>,
        )?;
        fs::copy(
            source_config.notes_dir.join(".homenas-notes-key"),
            test_config.notes_dir.join(".homenas-notes-key"),
        )?;

        let app = App::open(test_profile, true, Some(0))?;
        let (mut saved, plan) = {
            let s = app.store.lock().unwrap();
            (
                token(&s)?.context("测试副本中没有夸克连接")?,
                store::setting(&s, "backupPlan", Value::Null),
            )
        };
        let parent = plan["quarkFolderFid"]
            .as_str()
            .context("测试副本中没有选择夸克同步目录")?;
        let metadata = fs::metadata(&source_file)?;
        if metadata.len() <= 10 * 1024 * 1024 {
            bail!("真实多分片上传测试文件必须大于 10 MiB");
        }
        let expected = fs::read(&source_file)?;
        let extension = source_file
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .filter(|extension| {
                !extension.is_empty()
                    && extension
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
            .unwrap_or("bin");
        let test_root_name = format!("HomeNAS-upload-check-{}", uuid::Uuid::new_v4());
        let remote_name = format!(
            "HomeNAS-upload-payload-{}.{}",
            uuid::Uuid::new_v4(),
            extension
        );
        let bandwidth = api::num(&plan, "bandwidthKbps", 0).max(0) as u64;
        let mut test_root_fid = None;
        let verification = (|| -> Result<()> {
            let root_fid = create_remote_folder(&app, &mut saved, parent, &test_root_name)?;
            test_root_fid = Some(root_fid.clone());
            let models_fid = create_remote_folder(&app, &mut saved, &root_fid, "models")?;
            let labels_fid = create_remote_folder(&app, &mut saved, &models_fid, "labels")?;
            let uploaded = upload_file(
                &app,
                &mut saved,
                &source_file,
                &remote_name,
                &labels_fid,
                Arc::new(BandwidthLimiter::new(bandwidth)),
                |_, _| Ok(()),
            )?;
            let fid = uploaded["fid"]
                .as_str()
                .context("夸克没有返回已上传测试文件的编号")?;
            let download = signed_with_refresh(
                &app,
                &mut saved,
                "/open/v1/file/get_download_url",
                &json!({"fid":fid}),
            )?;
            let download_url = download["download_url"]
                .as_str()
                .context("夸克没有返回测试文件下载地址")?;
            let access = saved["accessToken"].as_str().context("夸克令牌无效")?;
            let response = reqwest::blocking::Client::builder()
                .no_proxy()
                .timeout(std::time::Duration::from_secs(300))
                .build()?
                .get(download_url)
                .header(
                    reqwest::header::COOKIE,
                    format!("x_pan_client_id={CLIENT_ID}; x_pan_access_token={access}"),
                )
                .send()?
                .error_for_status()?;
            if response.bytes()?.as_ref() != expected.as_slice() {
                bail!("夸克测试文件下载内容与本地文件不一致");
            }
            Ok(())
        })();
        let cleanup = test_root_fid.as_ref().map(|fid| {
            signed_with_refresh(
                &app,
                &mut saved,
                "/open/v1/file/delete",
                &json!({"fid_list":[fid],"action_type":1}),
            )
        });
        if let Some(Err(error)) = &cleanup {
            eprintln!("测试目录清理失败，请在夸克中删除 {test_root_name}：{error:#}");
        }
        if let Err(error) = verification {
            return Err(error);
        }
        let deleted = cleanup.context("夸克没有创建测试目录")??;
        if deleted["finish"].as_i64().is_some_and(|finish| finish != 1) {
            bail!("夸克未确认测试目录清理完成");
        }
        for name in [&test_root_name, &remote_name] {
            let search = signed_with_refresh(
                &app,
                &mut saved,
                "/agent/v1/file/search",
                &json!({"search_type":"mix","keyword":name,"size":50,"page":1}),
            )?;
            let results = search["file_list"]
                .as_array()
                .context("夸克未返回测试清理后的搜索结果")?;
            if results.iter().any(|item| {
                item["filename"].as_str() == Some(name.as_str())
                    || item["file_name"].as_str() == Some(name.as_str())
            }) {
                bail!("夸克搜索仍能找到测试项，请在网盘中删除 {name}");
            }
        }
        eprintln!("多级目录中的多分片测试文件上传、下载校验并已清理");
        Ok(())
    }

    #[test]
    #[ignore = "requires a copied local HomeNAS profile and a real Quark account"]
    fn live_quark_nested_sync_roundtrip() -> Result<()> {
        let source_profile = PathBuf::from(std::env::var("HOMENAS_LIVE_QUARK_PROFILE")?);
        let source_file = PathBuf::from(std::env::var("HOMENAS_LIVE_QUARK_FILE")?);
        let source_config: store::Config =
            serde_json::from_slice(&fs::read(source_profile.join("locations.json"))?)?;
        let temp = tempfile::tempdir()?;
        let test_profile = temp.path().join("profile");
        let mut test_config = source_config.clone();
        test_config.database_dir = test_profile.join("database");
        test_config.thumbnail_dir = test_profile.join("thumbnails");
        test_config.cache_dir = test_profile.join("cache");
        test_config.notes_dir = test_profile.join("notes");
        test_config.port = 0;
        test_config.lan = false;
        test_config.autostart = false;
        test_config.dav_enabled = false;
        test_config.dav_read_only = false;
        test_config.dav_port = 0;
        for directory in [
            &test_config.database_dir,
            &test_config.thumbnail_dir,
            &test_config.cache_dir,
            &test_config.notes_dir,
        ] {
            fs::create_dir_all(directory)?;
        }
        fs::write(
            test_profile.join("locations.json"),
            serde_json::to_vec_pretty(&test_config)?,
        )?;
        let source_db = rusqlite::Connection::open_with_flags(
            source_config.database_dir.join("homenas-rust.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        source_db.backup(
            "main",
            test_config.database_dir.join("homenas-rust.sqlite"),
            None::<fn(rusqlite::backup::Progress)>,
        )?;
        fs::copy(
            source_config.notes_dir.join(".homenas-notes-key"),
            test_config.notes_dir.join(".homenas-notes-key"),
        )?;

        let app = App::open(test_profile, true, Some(0))?;
        let (mut saved, plan, root_id, root_name) = {
            let s = app.store.lock().unwrap();
            let plan = store::setting(&s, "backupPlan", Value::Null);
            let root_id = plan["rootIds"][0]
                .as_i64()
                .context("测试副本中没有选择 NAS 根目录")?;
            let root_name: String =
                s.db.query_row("SELECT name FROM roots WHERE id=?1", [root_id], |row| {
                    row.get(0)
                })?;
            (
                token(&s)?.context("测试副本中没有夸克连接")?,
                plan,
                root_id,
                root_name,
            )
        };
        let parent = plan["quarkFolderFid"]
            .as_str()
            .context("测试副本中没有选择夸克同步目录")?
            .to_string();
        let upload_concurrency = match std::env::var("HOMENAS_LIVE_QUARK_CONCURRENCY") {
            Ok(value) => value.parse::<usize>()?,
            Err(_) => app.cloud_upload_concurrency.current(),
        };
        if !(1..=MAX_UPLOAD_CONCURRENCY).contains(&upload_concurrency) {
            bail!("真实夸克同步测试并发数必须在 1 到 {MAX_UPLOAD_CONCURRENCY} 之间");
        }
        let configured_bandwidth = api::num(&plan, "bandwidthKbps", 0).max(0) as u64;
        let bandwidth = match std::env::var("HOMENAS_LIVE_QUARK_BANDWIDTH_KBPS") {
            Ok(value) => value.parse::<u64>()?,
            Err(_) => configured_bandwidth,
        };
        let prefix = format!("HomeNAS-sync-check-{}", uuid::Uuid::new_v4());
        let extension = source_file
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .filter(|extension| {
                !extension.is_empty()
                    && extension
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
            .unwrap_or("bin");
        let filenames = (0..upload_concurrency)
            .map(|_| {
                format!(
                    "HomeNAS-sync-payload-{}.{}",
                    uuid::Uuid::new_v4(),
                    extension
                )
            })
            .collect::<Vec<_>>();
        let relative_dir = format!("{prefix}/models/labels");
        let expected = fs::read(&source_file)?;
        let source_root = temp.path().join("nas-source");
        let relative_files = filenames
            .iter()
            .map(|filename| format!("{relative_dir}/{filename}"))
            .collect::<Vec<_>>();
        for relative_file in &relative_files {
            let source_path = source_root.join(relative_file);
            fs::create_dir_all(source_path.parent().context("测试源目录无效")?)?;
            fs::copy(&source_file, &source_path)?;
        }
        {
            let s = app.store.lock().unwrap();
            s.db.execute(
                "UPDATE roots SET path=?1 WHERE id=?2",
                params![source_root.to_string_lossy(), root_id],
            )?;
        }
        let root_ids = plan["rootIds"]
            .as_array()
            .context("测试副本中没有选择 NAS 根目录")?
            .clone();
        let excluded_dirs = plan["excludedDirs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<_>>();
        let excluded_paths = plan["excludedPaths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        let job = uuid::Uuid::new_v4().to_string();
        let validation = (|| -> Result<()> {
            app.cloud_upload_concurrency.set(upload_concurrency);
            let result = sync_backup_inner(
                &app,
                &job,
                api::strv(&plan, "quarkFolder"),
                &parent,
                bandwidth,
                &root_ids,
                &excluded_dirs,
                &excluded_paths,
                false,
            )?;
            if result["files"].as_u64() != Some(filenames.len() as u64)
                || result["bytes"].as_u64() != Some((expected.len() * filenames.len()) as u64)
            {
                bail!("夸克同步计划没有完成 {upload_concurrency} 个并发测试文件");
            }
            let leaf_fid: String = app.store.lock().unwrap().db.query_row(
                "SELECT remote_fid FROM cloud_sync_checkpoints
                 WHERE kind='directory' AND root_id=?1 AND relative_path=?2",
                params![root_id, relative_dir],
                |row| row.get(0),
            )?;
            let mut file_fids = HashMap::new();
            for attempt in 0..10 {
                let items = list_all_files_app(&app, &mut saved, &leaf_fid)?;
                for filename in &filenames {
                    if let Some(fid) = items
                        .iter()
                        .find(|item| item["name"].as_str() == Some(filename.as_str()))
                        .and_then(|item| item["fid"].as_str())
                    {
                        file_fids.insert(filename.clone(), fid.to_string());
                    }
                }
                if file_fids.len() == filenames.len() {
                    break;
                }
                if attempt < 9 {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
            if file_fids.len() != filenames.len() {
                bail!(
                    "夸克同步完成后只找到 {}/{} 个并发测试文件",
                    file_fids.len(),
                    filenames.len()
                );
            }
            for filename in &filenames {
                let fid = file_fids
                    .get(filename)
                    .context("夸克同步完成后未在目标叶子目录找到文件")?;
                let download = signed_with_refresh(
                    &app,
                    &mut saved,
                    "/open/v1/file/get_download_url",
                    &json!({"fid":fid}),
                )?;
                let download_url = download["download_url"]
                    .as_str()
                    .context("夸克没有返回同步文件下载地址")?;
                let access = saved["accessToken"].as_str().context("夸克令牌无效")?;
                let bytes = reqwest::blocking::Client::builder()
                    .no_proxy()
                    .timeout(std::time::Duration::from_secs(300))
                    .build()?
                    .get(download_url)
                    .header(
                        reqwest::header::COOKIE,
                        format!("x_pan_client_id={CLIENT_ID}; x_pan_access_token={access}"),
                    )
                    .send()?
                    .error_for_status()?
                    .bytes()?;
                if bytes.as_ref() != expected.as_slice() {
                    bail!("同步目录中的夸克文件下载内容与本地文件不一致：{filename}");
                }
            }
            Ok(())
        })();
        let root_fid = app
            .store
            .lock()
            .unwrap()
            .db
            .query_row(
                "SELECT remote_fid FROM cloud_sync_checkpoints
                 WHERE kind='directory' AND root_id=?1 AND relative_path=?2",
                params![root_id, prefix],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let cleanup = root_fid.as_ref().map(|fid| {
            signed_with_refresh(
                &app,
                &mut saved,
                "/open/v1/file/delete",
                &json!({"fid_list":[fid],"action_type":1}),
            )
        });
        if let Some(Err(error)) = &cleanup {
            eprintln!("同步测试目录清理失败，请在夸克中删除 {prefix}：{error:#}");
        }
        if let Err(error) = validation {
            return Err(error);
        }
        let deleted = cleanup.context("夸克同步没有创建测试目录")??;
        if deleted["finish"].as_i64().is_some_and(|finish| finish != 1) {
            bail!("夸克未确认同步测试目录清理完成");
        }
        for name in std::iter::once(prefix.as_str()).chain(filenames.iter().map(String::as_str)) {
            let search = signed_with_refresh(
                &app,
                &mut saved,
                "/agent/v1/file/search",
                &json!({"search_type":"mix","keyword":name,"size":50,"page":1}),
            )?;
            let results = search["file_list"]
                .as_array()
                .context("夸克未返回同步测试清理后的搜索结果")?;
            if results.iter().any(|item| {
                item["filename"].as_str() == Some(name) || item["file_name"].as_str() == Some(name)
            }) {
                bail!("夸克搜索仍能找到同步测试项，请在网盘中删除 {name}");
            }
        }
        eprintln!("同步计划已创建多级目录，上传并校验文件内容后清理测试目录");
        let _ = root_name;
        Ok(())
    }

    #[test]
    fn upload_part_retries_only_transient_statuses_with_bounded_delay() {
        assert!(retryable_upload_status(
            reqwest::StatusCode::TOO_MANY_REQUESTS
        ));
        assert!(retryable_upload_status(
            reqwest::StatusCode::SERVICE_UNAVAILABLE
        ));
        assert!(retryable_upload_status(reqwest::StatusCode::BAD_GATEWAY));
        assert!(!retryable_upload_status(reqwest::StatusCode::BAD_REQUEST));
        assert!(!retryable_upload_status(reqwest::StatusCode::FORBIDDEN));
        assert_eq!(UPLOAD_PART_MAX_ATTEMPTS, 6);
        assert_eq!(upload_retry_delay(1), std::time::Duration::from_secs(1));
        assert_eq!(upload_retry_delay(2), std::time::Duration::from_secs(2));
        assert_eq!(upload_retry_delay(3), std::time::Duration::from_secs(4));
        assert_eq!(upload_retry_delay(4), std::time::Duration::from_secs(8));
        assert_eq!(upload_retry_delay(5), std::time::Duration::from_secs(16));
        assert_eq!(upload_retry_delay(6), std::time::Duration::from_secs(16));
        assert_eq!(upload_retry_delay(99), std::time::Duration::from_secs(16));
    }

    #[test]
    fn upload_part_retries_remote_body_receiver_disconnects_only() {
        assert!(retryable_upload_transport_parts(
            true,
            false,
            false,
            false,
            "request or response body error <- send failed because receiver is gone"
        ));
        assert!(!retryable_upload_transport_parts(
            true,
            false,
            false,
            false,
            "request or response body error <- failed to read file: access denied"
        ));
        assert!(!retryable_upload_transport_parts(
            true,
            false,
            false,
            false,
            "request or response body error <- unexpected end of file"
        ));
        assert!(retryable_upload_transport_parts(
            false,
            false,
            false,
            true,
            "connection reset by peer"
        ));
    }

    #[test]
    fn upload_part_refreshes_urls_only_for_oss_signature_mismatch() {
        assert!(retryable_upload_signature(
            reqwest::StatusCode::FORBIDDEN,
            "SignatureDoesNotMatch"
        ));
        assert!(!retryable_upload_signature(
            reqwest::StatusCode::FORBIDDEN,
            "AccessDenied"
        ));
        assert!(!retryable_upload_signature(
            reqwest::StatusCode::BAD_REQUEST,
            "SignatureDoesNotMatch"
        ));
    }

    #[test]
    fn upload_part_lookup_returns_the_fresh_part_record() {
        let first = json!({"part_number":1,"upload_url":"https://old.example/upload"});
        let second = json!({"part_number":2,"upload_url":"https://new.example/upload"});
        assert_eq!(
            upload_part_info(&[first, second.clone()], 2).unwrap(),
            second
        );
        assert!(upload_part_info(&[], 1).is_err());
    }

    #[test]
    fn upload_finish_request_preserves_oss_etag_quoting() {
        let etag = upload_etag("  \"d41d8cd98f00b204e9800998ecf8427e\"  ");
        let request = upload_finish_request("task-123", &[json!({"part_number":1,"etag":etag})]);
        assert_eq!(
            request,
            json!({"task_id":"task-123","part_info_list":[{"part_number":1,"etag":"\"d41d8cd98f00b204e9800998ecf8427e\""}]})
        );
    }

    #[test]
    fn empty_file_upload_finish_uses_an_empty_part_list() {
        let request = upload_finish_request("empty-task", &[]);
        assert_eq!(request, json!({"task_id":"empty-task","part_info_list":[]}));
    }

    #[test]
    fn upload_finish_accepts_provider_success_shapes_and_reports_only_safe_metadata() {
        assert!(upload_finish_confirmed(&json!({"finish":1})));
        assert!(upload_finish_confirmed(&json!({"finish":"1"})));
        assert!(upload_finish_confirmed(&json!({"finish":true})));
        assert!(upload_finish_confirmed(&json!({"fid":"file-id"})));
        assert!(!upload_finish_confirmed(&json!({"finish":0,"fid":""})));

        let detail = upload_finish_diagnostic(&json!({
            "finish":"false",
            "fid":"opaque-file-id",
            "upload_url":"https://host/upload?signature=secret",
            "access_token":"secret-token"
        }));
        assert!(detail.contains("response_fields=["));
        for field in ["access_token", "finish", "fid", "upload_url"] {
            assert!(detail.contains(field));
        }
        assert!(detail.contains("finish_type=string"));
        assert!(detail.contains("fid_present=true"));
        assert!(!detail.contains("opaque-file-id"));
        assert!(!detail.contains("https://"));
        assert!(!detail.contains("secret-token"));
    }

    #[test]
    fn upload_part_error_keeps_provider_diagnostics_without_signed_urls() {
        let error = upload_part_error(
            reqwest::StatusCode::BAD_REQUEST,
            None,
            "<Error><Code>InvalidArgument</Code><Message>bad upload request</Message><RequestId>trace-123</RequestId><Key>https://host/file?uploadId=secret</Key></Error>",
        );
        assert!(error.contains("HTTP 400"));
        assert!(error.contains("code=InvalidArgument"));
        assert!(error.contains("request_id=trace-123"));
        assert!(error.contains("bad upload request"));
        assert!(!error.contains("https://"));
        assert!(!error.contains("uploadId=secret"));
        let mismatch = upload_part_error(
            reqwest::StatusCode::FORBIDDEN,
            None,
            "<Error><Code>SignatureDoesNotMatch</Code><Message>signature mismatch</Message><StringToSign>OSS4-HMAC-SHA256\n20261121T073217Z\n20261121/cn-shenzhen/oss/aliyun_v4_request\n025f185a849073948bbd4c9583989d519bf39a73e2fae89b96d3e79f305251a6</StringToSign></Error>",
        );
        assert!(mismatch.contains("oss_signature_format=OSS4"));
        assert!(mismatch.contains("oss_signed_time=20261121T073217Z"));
        assert!(
            mismatch.contains("oss_credential_scope=20261121/cn-shenzhen/oss/aliyun_v4_request")
        );
        assert!(
            !mismatch.contains("025f185a849073948bbd4c9583989d519bf39a73e2fae89b96d3e79f305251a6")
        );
    }

    #[test]
    fn oss_upload_declares_unsigned_payload_hash() {
        let client = reqwest::blocking::Client::new();
        let request = oss_upload_request(
            &client,
            url::Url::parse("https://oss.example.test/upload").unwrap(),
            &json!({"signature":"signed-value","date":"Sat, 21 Nov 2026 07:32:17 GMT","content_type":"application/octet-stream","content_md5":"md5-value","x_oss_date":"20261121T073217Z"}),
            &json!({}),
            None,
        )
        .unwrap()
        .build()
        .unwrap();
        assert_eq!(
            request.headers()["x-oss-content-sha256"],
            "UNSIGNED-PAYLOAD"
        );
        assert_eq!(request.headers()["authorization"], "signed-value");
        assert!(!request.headers().contains_key(reqwest::header::DATE));
        assert_eq!(
            request.headers()[reqwest::header::CONTENT_TYPE],
            "application/octet-stream"
        );
        assert_eq!(request.headers()["content-md5"], "md5-value");
        assert_eq!(request.headers()["x-oss-date"], "20261121T073217Z");
        assert_eq!(
            oss_v4_date("Sat, 21 Nov 2026 07:32:17 GMT").as_deref(),
            Some("20261121T073217Z")
        );
        let dated_request = oss_upload_request(
            &client,
            url::Url::parse("https://oss.example.test/upload").unwrap(),
            &json!({"signature":"signed-value"}),
            &json!({}),
            Some("Sat, 21 Nov 2026 07:32:17 GMT"),
        )
        .unwrap()
        .build()
        .unwrap();
        assert!(!dated_request.headers().contains_key(reqwest::header::DATE));
        assert_eq!(dated_request.headers()["x-oss-date"], "20261121T073217Z");
        let info_date_request = oss_upload_request(
            &client,
            url::Url::parse("https://oss.example.test/upload").unwrap(),
            &json!({"signature":"signed-value","date":"Sat, 21 Nov 2026 07:32:17 GMT"}),
            &json!({}),
            None,
        )
        .unwrap()
        .build()
        .unwrap();
        assert_eq!(
            info_date_request.headers()["x-oss-date"],
            "20261121T073217Z"
        );
        assert_eq!(
            oss_v4_date("20261121T073217Z").as_deref(),
            Some("20261121T073217Z")
        );
        let part_headers_request = oss_upload_request(
            &client,
            url::Url::parse("https://oss.example.test/upload").unwrap(),
            &json!({"signature":"signed-value"}),
            &json!({"content-md5":"part-md5","Content-Type":"application/octet-stream","x_oss_content_sha256":"part-payload"}),
            None,
        )
        .unwrap()
        .build()
        .unwrap();
        assert_eq!(part_headers_request.headers()["content-md5"], "part-md5");
        assert_eq!(
            part_headers_request.headers()[reqwest::header::CONTENT_TYPE],
            "application/octet-stream"
        );
        assert_eq!(
            part_headers_request.headers()["x-oss-content-sha256"],
            "part-payload"
        );
        assert_eq!(
            signature_info_fields(
                &json!({"signature":"secret","date":"date-value","content_md5":"md5"})
            ),
            "content_md5,date,signature"
        );
        assert_eq!(
            safe_auth_type(&json!({"auth_type":"OSS4"})).as_deref(),
            Some("OSS4")
        );
        assert_eq!(safe_auth_type(&json!({"auth_type":"secret value"})), None);
    }

    #[test]
    fn oss_authorization_diagnostic_exposes_format_without_credentials_or_signature() {
        let detail = oss_authorization_diagnostic(
            "OSS4-HMAC-SHA256 Credential=secret-key/20261121/cn-shenzhen/oss/aliyun_v4_request,AdditionalHeaders=host;x-oss-date,Signature=secret-signature",
        );
        assert!(detail.contains("authorization_format=oss4"));
        assert!(detail.contains("authorization_fields=[Credential,AdditionalHeaders,Signature]"));
        assert!(detail.contains("authorization_signed_headers=[host;x-oss-date]"));
        assert!(!detail.contains("secret-key"));
        assert!(!detail.contains("secret-signature"));
        assert_eq!(
            oss_authorization_diagnostic("raw-signature"),
            "authorization_format=opaque"
        );
    }

    #[test]
    fn bandwidth_limiter_observes_live_bandwidth_changes() {
        let limiter = Arc::new(BandwidthLimiter::new(64));
        let first = limiter.next_read_size(32 * 1024);
        assert!(first <= 64 * 1024 / 10);
        assert_eq!(limiter.window.lock().unwrap().1, first as u64);
        limiter.set(10_240);
        assert_eq!(limiter.window.lock().unwrap().1, 0);
        let next = limiter.next_read_size(32 * 1024);
        assert!(next > first);
    }

    #[test]
    fn upload_concurrency_limiter_applies_runtime_limit_changes() {
        let limiter = Arc::new(UploadConcurrencyLimiter::new(2));
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let first = limiter.acquire(&cancelled).unwrap();
        let second = limiter.acquire(&cancelled).unwrap();
        assert_eq!(limiter.active(), 2);

        limiter.set(1);
        let worker_limiter = limiter.clone();
        let worker_cancelled = cancelled.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (acquired_tx, acquired_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let _slot = worker_limiter.acquire(&worker_cancelled).unwrap();
            acquired_tx.send(()).unwrap();
        });
        started_rx.recv().unwrap();
        assert!(
            acquired_rx
                .recv_timeout(std::time::Duration::from_millis(25))
                .is_err()
        );

        drop(first);
        assert!(
            acquired_rx
                .recv_timeout(std::time::Duration::from_millis(25))
                .is_err()
        );
        drop(second);
        acquired_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        worker.join().unwrap();
        assert_eq!(limiter.active(), 0);
    }

    #[test]
    fn throttled_upload_reader_caps_oss_body_chunks() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("payload");
        fs::write(&path, vec![7; 128 * 1024]).unwrap();
        let mut reader = ThrottledReader {
            file: fs::File::open(path).unwrap(),
            limiter: Arc::new(BandwidthLimiter::new(1024)),
        };
        let mut buffer = vec![0; 128 * 1024];
        assert_eq!(reader.read(&mut buffer).unwrap(), OSS_UPLOAD_READ_CHUNK_MAX);
        assert_eq!(reader.read(&mut buffer).unwrap(), OSS_UPLOAD_READ_CHUNK_MAX);
    }

    #[test]
    fn quark_error_details_keep_safe_metadata_and_redact_secrets() {
        let response = json!({
            "status": 400,
            "errno": "CCP_INVALID_REQUEST",
            "agent_msg": "上传分片参数无效",
            "error_info": "ccp error token=access_token=super-secret",
            "req_id": "request-123"
        });
        let detail = cloud_api_error(
            reqwest::StatusCode::BAD_REQUEST,
            "/open/v1/file/get_upload_urls",
            &response,
            Some("header-trace-1"),
        );

        assert!(detail.contains("HTTP 400"));
        assert!(detail.contains("CCP_INVALID_REQUEST"));
        assert!(detail.contains("request-123"));
        assert!(detail.contains("上传分片参数无效"));
        assert!(!detail.contains("super-secret"));

        let sanitized = safe_remote_text(
            "bad https://upload.example/path?sig=secret access_token=secret-value",
            240,
        );
        assert!(!sanitized.contains("https://"));
        assert!(!sanitized.contains("secret-value"));
        assert!(sanitized.contains("[链接已隐藏]"));
        assert!(sanitized.contains("[已隐藏]"));
    }

    #[test]
    fn quark_error_details_fall_back_to_response_header_request_id() {
        let response = json!({"status":400,"error_info":"ccp error"});
        let detail = cloud_api_error(
            reqwest::StatusCode::BAD_REQUEST,
            "/open/v1/file/get_upload_urls",
            &response,
            Some("edge-request-42"),
        );

        assert!(detail.contains("request_id=edge-request-42"));
    }
}

pub fn api(
    _app: &Arc<App>,
    s: &Store,
    u: &User,
    method: &str,
    p: &[&str],
    body: &Value,
    query: &Value,
    local: bool,
) -> Result<Reply> {
    owner(s, u, local)?;
    let saved = token(s)?;
    if method == "GET" && p.len() == 2 {
        return ok(
            json!({"connected":saved.is_some(),"account":saved.as_ref().and_then(|v|v["userId"].as_str()),"authorizeUrl":store::setting(s,"quarkAuthorize",Value::Null)}),
        );
    }
    if method == "GET" && p.get(2) == Some(&"quota") {
        let mut saved = refresh_token(s, saved.context("请先连接夸克网盘")?, false)?;
        let request = |saved: &Value| {
            let access = saved["accessToken"].as_str().context("夸克令牌无效")?;
            let device = saved["deviceId"].as_str().unwrap_or("");
            signed(
                "GET",
                "/open/v1/user/get_vip_info",
                Some(access),
                Some(device),
                None,
            )
        };
        let data = match request(&saved) {
            Err(error) if error.to_string().contains("Access Token无效") => {
                saved = refresh_token(s, saved, true)?;
                request(&saved)?
            }
            result => result?,
        };
        let used = quota_bytes(&data, "used")?;
        let capacity = quota_bytes(&data, "capacity")?;
        return ok(json!({"used":used,"capacity":capacity}));
    }
    if method == "GET" && p.get(2) == Some(&"download") {
        let fid = query["fid"].as_str().context("文件编号无效")?;
        cloud_fid(fid, "文件编号")?;
        let saved = refresh_token(s, saved.context("请先连接夸克网盘")?, false)?;
        let access = saved["accessToken"].as_str().context("夸克令牌无效")?;
        let device = saved["deviceId"].as_str().unwrap_or("");
        let data = signed(
            "POST",
            "/open/v1/file/get_download_url",
            Some(access),
            Some(device),
            Some(&json!({"fid":fid})),
        )?;
        let url = data["download_url"]
            .as_str()
            .filter(|url| !url.is_empty())
            .context("夸克未返回下载地址")?;
        let parsed = url::Url::parse(url).context("夸克下载地址无效")?;
        if parsed.scheme() != "https"
            || parsed.host_str().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            bail!("夸克返回了不安全的下载地址");
        }
        let name = data["file_name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or("download");
        return Ok(Reply::CloudDownload(
            url.to_string(),
            access.to_string(),
            name.to_string(),
        ));
    }
    if method == "POST" && p.get(2) == Some(&"connect") {
        let device = uuid::Uuid::new_v4().to_string();
        let data = signed(
            "POST",
            "/agent/v1/get_authorize_page_url",
            None,
            None,
            Some(
                &json!({"client_device_id":device,"device_name":DEVICE_NAME,"agent_id":"homenas","client_id":CLIENT_ID,"work_dir":"homenas","is_cloud_agent":"false","is_unsure_agent":"false"}),
            ),
        )?;
        let page = data["page_code"].as_str().context("夸克未返回授权编号")?;
        store::set_setting(
            s,
            "quarkAuthorize",
            &json!({"pageCode":page,"deviceId":data["device_id"],"url":data["authorize_page_url"],"createdAt":crate::activity::now()}),
        )?;
        return ok(json!({"url":data["authorize_page_url"]}));
    }
    if method == "POST" && p.get(2) == Some(&"poll") {
        let pending = store::setting(s, "quarkAuthorize", Value::Null);
        let page = pending["pageCode"].as_str().context("请先开始夸克授权")?;
        if crate::activity::now() - pending["createdAt"].as_i64().unwrap_or(0) > AUTH_WINDOW_MS {
            bail!("授权已过期，请重新开始");
        }
        let response = signed_get(
            "/agent/v1/oauth/get_aac_by_pagecode",
            &[("page_code", page)],
        )?;
        let code = response["agent_auth_code"]
            .as_str()
            .filter(|v| !v.is_empty());
        let Some(code) = code else {
            return ok(json!({"authorized":false}));
        };
        exchange_agent_code(s, code)?;
        return ok(json!({"authorized":true}));
    }
    if method == "POST" && p.get(2) == Some(&"code") {
        exchange_agent_code(s, api::strv(body, "code"))?;
        return ok(json!({"authorized":true}));
    }
    if method == "DELETE" && p.get(2) == Some(&"connect") {
        store::set_setting(s, "quarkToken", &Value::Null)?;
        store::set_setting(s, "quarkAuthorize", &Value::Null)?;
        return ok(json!({"connected":false}));
    }
    let mut saved = refresh_token(s, saved.context("请先连接夸克网盘")?, false)?;
    let access = saved["accessToken"].as_str().context("夸克令牌无效")?;
    let device = saved["deviceId"].as_str().unwrap_or("");
    if method == "POST" && p.get(2) == Some(&"search") {
        let keyword = api::strv(body, "keyword");
        if keyword.trim().chars().count() < 2 || keyword.chars().count() > 50 {
            bail!("请输入 2 至 50 个字符的搜索词");
        }
        let data = signed(
            "POST",
            "/agent/v1/file/search",
            Some(access),
            Some(device),
            Some(&json!({"search_type":"mix","keyword":keyword,"size":50,"page":1})),
        )?;
        return ok(json!({"items":data["file_list"].as_array().cloned().unwrap_or_default()}));
    }
    if method == "POST" && p.get(2) == Some(&"list") {
        let parent = body.get("pdirFid").and_then(Value::as_str).unwrap_or("0");
        cloud_fid(parent, "目录编号")?;
        let data = list_files(s, &mut saved, parent)?;
        let items = directory_items(&data, parent)?;
        return ok(json!({"parentFid":parent,"items":items}));
    }
    if method == "POST" && p.get(2) == Some(&"delete") {
        let fids = if let Some(fids) = body.get("fids").and_then(Value::as_array) {
            fids.iter()
                .map(|fid| {
                    let fid = fid.as_str().context("项目编号无效")?;
                    cloud_fid(fid, "项目编号")?;
                    Ok(fid)
                })
                .collect::<Result<Vec<_>>>()?
        } else {
            let fid = api::strv(body, "fid");
            cloud_fid(fid, "项目编号")?;
            vec![fid]
        };
        if fids.is_empty() || fids.len() > 100 {
            bail!("一次最多删除 100 个项目");
        }
        let unique = fids
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>();
        if unique.len() != fids.len() {
            bail!("删除列表包含重复项目");
        }
        let mut delete_batch = |batch: &[&str]| -> Result<()> {
            let data = signed(
                "POST",
                "/open/v1/file/delete",
                Some(access),
                None,
                Some(&json!({"fid_list":batch,"action_type":1})),
            )?;
            if data["finish"].as_i64().is_some_and(|finish| finish != 1) {
                bail!("夸克删除任务尚未完成，请稍后刷新网盘内容");
            }
            Ok(())
        };
        let (deleted, missing) = delete_fids_with_retry(&fids, &mut delete_batch)?;
        return ok(json!({"deleted":deleted,"missing":missing}));
    }
    if method == "POST" && p.get(2) == Some(&"move") {
        let fids = body
            .get("fids")
            .and_then(Value::as_array)
            .context("请选择要移动的项目")?;
        if fids.is_empty() || fids.len() > 100 {
            bail!("一次最多移动 100 个项目");
        }
        let mut unique = std::collections::HashSet::with_capacity(fids.len());
        let fids = fids
            .iter()
            .map(|fid| {
                let fid = fid.as_str().context("项目编号无效")?;
                cloud_fid(fid, "项目编号")?;
                if !unique.insert(fid) {
                    bail!("移动列表包含重复项目");
                }
                Ok(fid)
            })
            .collect::<Result<Vec<_>>>()?;
        let target = body
            .get("targetFid")
            .and_then(Value::as_str)
            .context("目标目录无效")?;
        cloud_fid(target, "目标目录编号")?;
        let data = signed(
            "POST",
            "/open/v1/file/move",
            Some(access),
            Some(device),
            Some(&json!({"fid_list":fids,"to_pdir_fid":target,"action_type":1})),
        )?;
        if data["finish"].as_i64() != Some(1) {
            bail!("夸克移动任务尚未完成，请稍后刷新网盘内容");
        }
        return ok(json!({"moved":fids.len()}));
    }
    if method == "POST" && p.get(2) == Some(&"folder") {
        let name = api::strv(body, "name").trim();
        let parent = body.get("pdirFid").and_then(Value::as_str).unwrap_or("0");
        cloud_fid(parent, "目录编号")?;
        if name.is_empty() || name.chars().count() > 80 || name.contains(['/', '\\']) {
            bail!("文件夹名称无效");
        }
        let data = signed(
            "POST",
            "/open/v1/dir",
            Some(access),
            Some(device),
            Some(&json!({"dir_path":name,"pdir_fid":parent})),
        )?;
        return ok(json!({"folder":data}));
    }
    bail!("404:网盘操作不存在")
}
