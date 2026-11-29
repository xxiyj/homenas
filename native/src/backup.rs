//! Versioned, checksum-verified backups. Recovery always creates a new directory.
use crate::{
    activity,
    api::{self, Reply, ok},
    paths,
    store::{self, App, Store, User},
};
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use anyhow::{Context, Result, bail};
use rand::RngCore;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};
use zeroize::Zeroizing;
const CHUNK: usize = 1024 * 1024;
const ROUNDS: u32 = 600_000;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    format: String,
    id: String,
    created_at: i64,
    encrypted: bool,
    salt: String,
    files: usize,
    bytes: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    path: String,
    blob: String,
    size: u64,
    sha256: String,
    directory: bool,
}
#[derive(Serialize, Deserialize)]
struct Manifest {
    roots: Vec<(i64, String)>,
    entries: Vec<Entry>,
}

fn owner(s: &Store, user: &User) -> Result<()> {
    let current = store::user_by_id(s, user.id)?;
    if current.uuid != user.uuid {
        bail!("403:账号身份已变化");
    }
    current.owner()
}
fn local_owner(s: &Store, u: &User, local: bool) -> Result<()> {
    owner(s, u)?;
    if !local {
        bail!("403:备份及恢复只能在 NAS 本机操作");
    }
    Ok(())
}
fn clean_absolute(raw: &str) -> Result<PathBuf> {
    let p = PathBuf::from(raw);
    if !p.is_absolute()
        || p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("请选择不含 .. 的绝对路径");
    }
    for parent in p.ancestors() {
        if fs::symlink_metadata(parent).is_ok() && paths::reparse(parent)? {
            bail!("目录不能包含链接或重解析点");
        }
    }
    Ok(p)
}
fn repository(app: &App, s: &Store, raw: &str) -> Result<PathBuf> {
    let parent = clean_absolute(raw)?;
    if !parent.is_dir() {
        bail!("备份位置必须是已存在的文件夹");
    }
    let parent = fs::canonicalize(parent)?;
    let p = parent.join("HomeNAS-Backups");
    clean_absolute(&p.to_string_lossy())?;
    let mut forbidden = vec![
        app.base.clone(),
        s.config.database_dir.clone(),
        s.config.notes_dir.clone(),
        s.config.cache_dir.clone(),
        s.config.thumbnail_dir.clone(),
    ];
    forbidden.extend(
        s.db.prepare("SELECT path FROM roots")?
            .query_map([], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    );
    if forbidden
        .iter()
        .any(|r| paths::within(&p, r) || paths::within(r, &p))
    {
        bail!("备份位置不能与共享目录或应用数据重叠，请选择独立目录");
    }
    Ok(p)
}
fn derive(password: &str, salt: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut key = Zeroizing::new(vec![0; 32]);
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, ROUNDS, &mut key);
    key
}
fn public_plan(plan: &Value) -> Value {
    let mut p = plan.clone();
    p.as_object_mut().map(|o| o.remove("wrappedKey"));
    p.as_object_mut().map(|o| {
        o.remove("salt");
        o.remove("intervalHours");
    });
    p["intervalMinutes"] = json!(
        plan["intervalMinutes"]
            .as_i64()
            .unwrap_or_else(|| plan["intervalHours"].as_i64().unwrap_or(1) * 60)
    );
    if !p["excludedDirs"].is_array() {
        p["excludedDirs"] = json!(crate::cloud::EXCLUDED_DIRECTORY_OPTIONS);
    }
    p
}
fn parse_excluded_dirs(value: &Value) -> Result<Vec<String>> {
    let Some(values) = value.as_array() else {
        return Ok(crate::cloud::EXCLUDED_DIRECTORY_OPTIONS
            .iter()
            .map(|name| name.to_string())
            .collect());
    };
    let mut result = Vec::new();
    for value in values {
        let name = value.as_str().context("排除目录设置无效")?;
        if !crate::cloud::EXCLUDED_DIRECTORY_OPTIONS.contains(&name) {
            bail!("不支持排除目录：{name}");
        }
        if !result.iter().any(|saved| saved == name) {
            result.push(name.to_string());
        }
    }
    Ok(result)
}
fn parse_excluded_paths(value: &Value, root_ids: &[i64], s: &Store) -> Result<Vec<String>> {
    let Some(values) = value.as_array() else {
        return Ok(Vec::new());
    };
    if values.len() > 100 {
        bail!("最多可添加 100 个排除目录");
    }
    let roots = root_ids
        .iter()
        .map(|id| {
            let raw: String =
                s.db.query_row("SELECT path FROM roots WHERE id=?1", [id], |row| row.get(0))?;
            let root = clean_absolute(&raw)?;
            fs::canonicalize(root).context("同步目录当前不可用")
        })
        .collect::<Result<Vec<_>>>()?;
    let mut result: Vec<String> = Vec::new();
    for value in values {
        let raw = value.as_str().context("排除目录路径无效")?;
        let path = clean_absolute(raw)?;
        if !path.is_dir() {
            bail!("排除目录必须是当前存在的文件夹");
        }
        let path = fs::canonicalize(path)?;
        if !roots
            .iter()
            .any(|root| paths::within(&path, root) && paths::norm(&path) != paths::norm(root))
        {
            bail!("排除目录必须位于已选同步目录内部，且不能是同步目录本身");
        }
        let canonical = path.to_string_lossy().to_string();
        if !result
            .iter()
            .any(|saved| paths::norm(Path::new(saved)) == paths::norm(&path))
        {
            result.push(canonical);
        }
    }
    Ok(result)
}
fn save_plan(app: &App, s: &Store, b: &Value) -> Result<Value> {
    let target = api::strv(b, "target").trim();
    let roots = b["rootIds"]
        .as_array()
        .context("请选择备份目录，可留空仅备份应用数据")?;
    let mut ids = vec![];
    for v in roots {
        let id = v.as_i64().context("目录编号不合法")?;
        let exists: bool = s.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM roots WHERE id=?1)",
            [id],
            |r| r.get(0),
        )?;
        if !exists {
            bail!("共享目录不存在");
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let interval = b["intervalMinutes"]
        .as_i64()
        .unwrap_or_else(|| api::num(b, "intervalHours", 1) * 60)
        .clamp(1, 1440);
    if target.is_empty() {
        bail!("请选择备份磁盘和文件夹");
    }
    let (saved_target, repo) = if target.is_empty() {
        (String::new(), String::new())
    } else {
        let repo = repository(app, s, target)?;
        (
            fs::canonicalize(PathBuf::from(target))?
                .to_string_lossy()
                .to_string(),
            repo.to_string_lossy().to_string(),
        )
    };
    let excluded_dirs = parse_excluded_dirs(&b["excludedDirs"])?;
    let excluded_paths = parse_excluded_paths(&b["excludedPaths"], &ids, s)?;
    let plan = json!({"target":saved_target,"repository":repo,"rootIds":ids,"enabled":b["enabled"].as_bool().unwrap_or(false),"intervalMinutes":interval,"excludedDirs":excluded_dirs,"excludedPaths":excluded_paths,"syncMode":"versioned","savedAt":activity::now()});
    let previous = store::setting(s, "backupPlan", json!({}));
    let mut protected = store::setting(s, "backupProtectedRoots", json!([]));
    if !repo.is_empty()
        && !protected.as_array().unwrap().iter().any(|v| {
            v.as_str()
                .is_some_and(|x| paths::norm(Path::new(x)) == paths::norm(Path::new(&repo)))
        })
    {
        protected.as_array_mut().unwrap().push(json!(repo));
    }
    store::set_setting(s, "backupProtectedRoots", &protected)?;
    store::set_setting(s, "backupPlan", &plan)?;
    if previous["rootIds"] != plan["rootIds"]
        || previous["enabled"] != plan["enabled"]
        || previous["target"] != plan["target"]
        || previous["excludedDirs"] != plan["excludedDirs"]
        || previous["excludedPaths"] != plan["excludedPaths"]
        || previous["syncMode"] != plan["syncMode"]
    {
        store::set_setting(s, "backupSourceFingerprint", &json!(""))?;
        store::set_setting(s, "backupLastAttempt", &json!(0))?;
    }
    Ok(plan)
}
fn execution_plan(app: &App, s: &Store, plan: Value) -> Result<Value> {
    if api::strv(&plan, "target").is_empty() {
        bail!("请先选择备份磁盘和文件夹");
    }
    repository(app, s, api::strv(&plan, "target"))?;
    Ok(plan)
}
pub fn api(
    app: &Arc<App>,
    s: &Store,
    u: &User,
    m: &str,
    p: &[&str],
    b: &Value,
    local: bool,
) -> Result<Reply> {
    local_owner(s, u, local)?;
    let plan = store::setting(s, "backupPlan", json!({}));
    if m == "GET" && p.len() == 2 {
        let mut versions = vec![];
        if let Some(dir) = plan["repository"].as_str().filter(|dir| !dir.is_empty()) {
            let dir = clean_absolute(dir)?;
            if dir.is_dir() {
                for entry in fs::read_dir(dir)? {
                    let entry = entry?;
                    let name = entry.file_name().to_string_lossy().to_string();
                    if uuid::Uuid::parse_str(&name).is_ok() && !paths::reparse(&entry.path())? {
                        if let Ok(h) = read_header(&entry.path()) {
                            if h.id == name {
                                versions.push(json!(h));
                            }
                        }
                    }
                }
            }
        }
        versions.sort_by_key(|v| std::cmp::Reverse(v["createdAt"].as_i64().unwrap_or(0)));
        return ok(
            json!({"plan":public_plan(&plan),"versions":versions,"busy":app.work_busy.load(Ordering::Acquire),"lastSuccess":store::setting(s,"backupLastSuccess",json!(0)),"lastAttempt":store::setting(s,"backupLastAttempt",json!(0))}),
        );
    }
    if m == "PUT" && p.get(2) == Some(&"plan") && p.len() == 3 {
        if app.work_busy.load(Ordering::Acquire) {
            bail!("409:备份或恢复正在执行，请完成后修改计划");
        }
        let plan = save_plan(app, s, b)?;
        return ok(json!({"plan":public_plan(&plan)}));
    }
    if m == "PUT" && p.get(2) == Some(&"exclusions") && p.len() == 3 {
        let excluded_dirs = parse_excluded_dirs(&b["excludedDirs"])?;
        let mut plan = store::setting(s, "backupPlan", json!({}));
        let root_ids = plan["rootIds"].as_array().context("请先保存同步目录")?;
        let root_ids = root_ids
            .iter()
            .map(|value| value.as_i64().context("同步目录编号不合法"))
            .collect::<Result<Vec<_>>>()?;
        let excluded_paths = parse_excluded_paths(&b["excludedPaths"], &root_ids, s)?;
        plan["excludedDirs"] = json!(excluded_dirs);
        plan["excludedPaths"] = json!(excluded_paths);
        plan["savedAt"] = json!(activity::now());
        store::set_setting(s, "backupPlan", &plan)?;
        store::set_setting(s, "backupSourceFingerprint", &json!(""))?;
        store::set_setting(s, "backupLastAttempt", &json!(0))?;
        return ok(json!({"plan":public_plan(&plan)}));
    }
    if m == "POST" && p.get(2) == Some(&"run") && p.len() == 3 {
        let mut plan = execution_plan(app, s, plan)?;
        plan["sourceFingerprint"] = json!(source_fingerprint(&plan, s)?);
        let id = launch(app, s, u.clone(), plan, None, None)?;
        return ok(json!({"id":id}));
    }
    if m == "POST" && p.get(2) == Some(&"restore") && p.len() == 3 {
        let id = api::strv(b, "id");
        uuid::Uuid::parse_str(id).context("备份编号不合法")?;
        let repo = repository(app, s, api::strv(&plan, "target"))?;
        let version = repo.join(id);
        let header = read_header(&version)?;
        if header.id != id {
            bail!("备份编号不匹配");
        }
        let target = clean_absolute(api::strv(b, "target"))?;
        if !target.is_dir() || fs::read_dir(&target)?.next().is_some() {
            bail!("恢复目标必须为已存在的空文件夹");
        }
        let target = fs::canonicalize(target)?;
        if paths::within(&target, &repo)
            || paths::within(&repo, &target)
            || paths::protected(s, &target, true)
        {
            bail!("恢复目标不能与备份或应用数据重叠");
        }
        let roots =
            s.db.prepare("SELECT path FROM roots")?
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        if roots
            .iter()
            .any(|r| paths::within(&target, Path::new(r)) || paths::within(Path::new(r), &target))
        {
            bail!("恢复目标不能与共享目录重叠");
        }
        let key = if header.encrypted {
            Some(derive(
                api::strv(b, "password"),
                &hex::decode(&header.salt)?,
            ))
        } else {
            None
        };
        let manifest = read_manifest(&version, key.as_deref().map(|v| v.as_slice()))?;
        let id = launch(
            app,
            s,
            u.clone(),
            plan,
            key,
            Some((version, target, manifest)),
        )?;
        return ok(json!({"id":id}));
    }
    bail!("404:备份操作不存在")
}
type Recovery = (PathBuf, PathBuf, Manifest);
fn launch(
    app: &Arc<App>,
    s: &Store,
    u: User,
    plan: Value,
    key: Option<Zeroizing<Vec<u8>>>,
    recovery: Option<Recovery>,
) -> Result<String> {
    if app.work_busy.swap(true, Ordering::AcqRel) {
        bail!("409:已有备份或恢复任务执行中");
    }
    let id = uuid::Uuid::new_v4().to_string();
    let kind = if recovery.is_some() {
        "restore"
    } else {
        "backup"
    };
    if let Err(e) = activity::work(s, &id, kind, "queued", json!({"message":"等待执行"})) {
        app.work_busy.store(false, Ordering::Release);
        return Err(e);
    }
    if kind == "backup" {
        if let Err(e) = store::set_setting(s, "backupLastAttempt", &json!(activity::now())) {
            app.work_busy.store(false, Ordering::Release);
            return Err(e);
        }
    }
    let a = app.clone();
    let job = id.clone();
    std::thread::spawn(move || {
        let _busy = Busy(a.clone());
        let _gate = a.gate.blocking_read();
        let result = (|| {
            let s = a.store.lock().unwrap();
            owner(&s, &u)?;
            drop(s);
            if let Some((version, target, manifest)) = recovery {
                restore(
                    &a,
                    &job,
                    &version,
                    &target,
                    manifest,
                    key.as_deref().map(|v| v.as_slice()),
                )
            } else {
                create(&a, &job, &plan, key.as_deref().map(|v| v.as_slice()))
            }
        })();
        let s = a.store.lock().unwrap();
        match result {
            Ok(detail) => {
                let _ = activity::work(&s, &job, kind, "complete", detail.clone());
                if kind == "backup" {
                    if let Some(fingerprint) = plan["sourceFingerprint"].as_str() {
                        let current_plan = store::setting(&s, "backupPlan", json!({}));
                        let same_sources = current_plan["rootIds"] == plan["rootIds"]
                            && current_plan["excludedDirs"] == plan["excludedDirs"]
                            && current_plan["excludedPaths"] == plan["excludedPaths"];
                        if same_sources {
                            let _ = store::set_setting(
                                &s,
                                "backupSourceFingerprint",
                                &json!(fingerprint),
                            );
                        } else {
                            let _ = store::set_setting(&s, "backupSourceFingerprint", &json!(""));
                            let _ = store::set_setting(&s, "backupLastAttempt", &json!(0));
                        }
                    }
                    let _ = store::set_setting(&s, "backupLastSuccess", &json!(activity::now()));
                    let _ = activity::notice(
                        &s,
                        "backup-failure",
                        "备份状态已恢复",
                        "最近备份已成功完成",
                        "backups",
                        false,
                    );
                }
            }
            Err(e) => {
                tracing::warn!("{kind} {job}: {e:#}");
                let message = e.to_string();
                let error_detail: String = format!("{e:#}").chars().take(1200).collect();
                let _ = activity::work(
                    &s,
                    &job,
                    kind,
                    "failed",
                    json!({"message":message,"errorDetail":error_detail}),
                );
                let _ = activity::notice(
                    &s,
                    "backup-failure",
                    "备份或恢复失败",
                    &message,
                    "backups",
                    true,
                );
            }
        }
    });
    Ok(id)
}
struct Busy(Arc<App>);
impl Drop for Busy {
    fn drop(&mut self) {
        self.0.work_busy.store(false, Ordering::Release);
    }
}
pub fn scheduled(app: &Arc<App>) -> Result<()> {
    if app.shutdown.is_cancelled() || app.work_busy.load(Ordering::Acquire) {
        return Ok(());
    }
    let s = app.store.lock().unwrap();
    let plan = store::setting(&s, "backupPlan", json!({}));
    if plan["enabled"] != true || api::strv(&plan, "target").is_empty() {
        return Ok(());
    }
    let last = store::setting(&s, "backupLastAttempt", json!(0))
        .as_i64()
        .unwrap_or(0);
    let previous = store::setting(&s, "backupSourceFingerprint", json!(""));
    let interval_minutes = api::num(
        &plan,
        "intervalMinutes",
        api::num(&plan, "intervalHours", 1) * 60,
    );
    if !backup_attempt_due(last, activity::now(), interval_minutes) {
        return Ok(());
    }
    // Record attempts even when an external backup disk is offline.
    store::set_setting(&s, "backupLastAttempt", &json!(activity::now()))?;
    if !api::strv(&plan, "target").is_empty()
        && let Err(e) = repository(app, &s, api::strv(&plan, "target"))
    {
        activity::notice(
            &s,
            "backup-failure",
            "计划备份未能启动",
            "备份位置不可用，请检查备份磁盘和计划",
            "backups",
            true,
        )?;
        return Err(e);
    }
    let user_id: i64 =
        s.db.query_row("SELECT id FROM users WHERE role='owner' LIMIT 1", [], |r| {
            r.get(0)
        })?;
    let u = store::user_by_id(&s, user_id)?;
    let mut plan = plan;
    let fingerprint = source_fingerprint(&plan, &s)?;
    if previous.as_str() == Some(&fingerprint) {
        return Ok(());
    }
    plan["sourceFingerprint"] = json!(fingerprint);
    let plan = execution_plan(app, &s, plan)?;
    launch(app, &s, u, plan, None, None)?;
    store::set_setting(&s, "backupLastAttempt", &json!(activity::now()))?;
    Ok(())
}

fn backup_attempt_due(last_attempt: i64, now: i64, interval_minutes: i64) -> bool {
    last_attempt <= 0
        || now.saturating_sub(last_attempt) >= interval_minutes.max(1).saturating_mul(60_000)
}

fn source_fingerprint(plan: &Value, s: &Store) -> Result<String> {
    let excluded_paths = plan["excludedPaths"]
        .as_array()
        .map(|paths| {
            paths
                .iter()
                .filter_map(Value::as_str)
                .map(PathBuf::from)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let excluded_dirs = parse_excluded_dirs(&plan["excludedDirs"])?;
    let mut roots = Vec::new();
    for id in plan["rootIds"].as_array().context("备份计划缺少目录")? {
        let id = id.as_i64().context("目录编号不合法")?;
        let path: String =
            s.db.query_row("SELECT path FROM roots WHERE id=?1", [id], |r| r.get(0))?;
        roots.push((id, PathBuf::from(path)));
    }
    let mut hasher = Sha256::new();
    for (id, root) in roots {
        clean_absolute(&root.to_string_lossy())?;
        if !root.is_dir() {
            bail!("共享目录 {id} 离线，无法检查备份变化");
        }
        hasher.update(id.to_le_bytes());
        let mut entries = Vec::new();
        for item in walkdir::WalkDir::new(&root)
            .follow_links(false)
            .min_depth(1)
            .into_iter()
            .filter_entry(|entry| {
                !paths::reparse(entry.path()).unwrap_or(true)
                    && !(entry.file_type().is_dir()
                        && crate::cloud::excluded_directory(entry.file_name(), &excluded_dirs))
                    && !excluded_paths
                        .iter()
                        .any(|path| paths::within(entry.path(), path))
            })
        {
            let item = item?;
            if paths::reparse(item.path())? {
                continue;
            }
            let relative = item
                .path()
                .strip_prefix(&root)?
                .to_string_lossy()
                .replace('\\', "/");
            let metadata = item.metadata()?;
            let is_file = item.file_type().is_file();
            let size = if is_file { metadata.len() } else { 0 };
            let modified = if is_file {
                metadata
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            } else {
                0
            };
            entries.push((relative, is_file, size, modified));
        }
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        for (relative, is_file, size, modified) in entries {
            hasher.update(relative.as_bytes());
            hasher.update([u8::from(is_file)]);
            hasher.update(size.to_le_bytes());
            hasher.update(modified.to_le_bytes());
        }
    }
    Ok(hex::encode(hasher.finalize()))
}
fn progress(
    app: &App,
    id: &str,
    kind: &str,
    files: usize,
    bytes: u64,
    message: &str,
) -> Result<()> {
    if app.shutdown.is_cancelled() {
        bail!("服务退出，任务已中断，已完成版本不受影响");
    }
    activity::work(
        &app.store.lock().unwrap(),
        id,
        kind,
        "running",
        json!({"files":files,"bytes":bytes,"message":message}),
    )
}
fn create(app: &App, id: &str, plan: &Value, key: Option<&[u8]>) -> Result<Value> {
    let repo = {
        let s = app.store.lock().unwrap();
        repository(app, &s, api::strv(plan, "target"))?
    };
    fs::create_dir_all(&repo)?;
    crate::platform::secure_file(&repo)?;
    let staging = repo.join(format!(".pending-{id}"));
    fs::create_dir(&staging)?;
    crate::platform::secure_file(&staging)?;
    let scratch = staging.join("scratch");
    let blobs = staging.join("blobs");
    let result = (|| {
        fs::create_dir(&scratch)?;
        crate::platform::secure_file(&scratch)?;
        fs::create_dir(&blobs)?;
        crate::platform::secure_file(&blobs)?;
        let (roots, config, secret) = {
            let s = app.store.lock().unwrap();
            s.db.backup(
                "main",
                scratch.join("homenas-rust.sqlite"),
                None::<fn(rusqlite::backup::Progress)>,
            )?;
            s.notes.backup(
                "main",
                scratch.join("homenas-rust-notes.sqlite"),
                None::<fn(rusqlite::backup::Progress)>,
            )?;
            crate::platform::secure_file(&scratch.join("homenas-rust.sqlite"))?;
            crate::platform::secure_file(&scratch.join("homenas-rust-notes.sqlite"))?;
            let mut roots = vec![];
            for id in plan["rootIds"].as_array().context("备份计划缺少目录")? {
                let id = id.as_i64().context("目录编号不合法")?;
                let (name, path) =
                    s.db.query_row("SELECT name,path FROM roots WHERE id=?1", [id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            PathBuf::from(r.get::<_, String>(1)?),
                        ))
                    })?;
                roots.push((id, name, path));
            }
            (roots, s.config.clone(), s.key.clone())
        };
        let excluded_dirs = parse_excluded_dirs(&plan["excludedDirs"])?;
        let excluded_paths = plan["excludedPaths"]
            .as_array()
            .map(|paths| {
                paths
                    .iter()
                    .filter_map(Value::as_str)
                    .map(PathBuf::from)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut manifest = Manifest {
            roots: roots
                .iter()
                .map(|(id, name, _)| (*id, name.clone()))
                .collect(),
            entries: vec![],
        };
        for name in ["homenas-rust.sqlite", "homenas-rust-notes.sqlite"] {
            let db = Connection::open_with_flags(
                scratch.join(name),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            let check: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
            if check != "ok" {
                bail!("数据库快照校验失败");
            }
        }
        store::atomic_write_secure(&scratch.join(".homenas-notes-key"), &secret)?;
        store::atomic_write(
            &scratch.join("locations.json"),
            &serde_json::to_vec(&config)?,
        )?;
        let mut bytes = 0;
        for name in [
            "homenas-rust.sqlite",
            "homenas-rust-notes.sqlite",
            ".homenas-notes-key",
            "locations.json",
        ] {
            let logical = format!("profile/{name}");
            let entry = save_file(app, &scratch.join(name), &blobs, &logical, key)?;
            bytes += entry.size;
            manifest.entries.push(entry);
        }
        let protected = {
            let s = app.store.lock().unwrap();
            paths::protected_paths(&s)
        };
        for (root_id, _, root) in roots {
            clean_absolute(&root.to_string_lossy())?;
            if !root.is_dir() {
                bail!("共享目录 {root_id} 离线，备份未完成");
            }
            let prefix = format!("files/{root_id}");
            manifest.entries.push(Entry {
                path: prefix.clone(),
                blob: String::new(),
                size: 0,
                sha256: String::new(),
                directory: true,
            });
            let walker = walkdir::WalkDir::new(&root)
                .follow_links(false)
                .min_depth(1)
                .into_iter()
                .filter_entry(|e| {
                    !protected.iter().any(|p| paths::within(e.path(), p))
                        && !(e.file_type().is_dir()
                            && crate::cloud::excluded_directory(e.file_name(), &excluded_dirs))
                        && !excluded_paths.iter().any(|p| paths::within(e.path(), p))
                        && !e.file_name().to_string_lossy().starts_with(".homenas-")
                        && !paths::reparse(e.path()).unwrap_or(true)
                });
            for entry in walker {
                let entry = entry?;
                if paths::reparse(entry.path())? {
                    continue;
                }
                let rel = entry
                    .path()
                    .strip_prefix(&root)?
                    .to_string_lossy()
                    .replace('\\', "/");
                for part in rel.split('/') {
                    paths::name(part)?;
                }
                let logical = format!("{prefix}/{rel}");
                if entry.file_type().is_dir() {
                    manifest.entries.push(Entry {
                        path: logical,
                        blob: String::new(),
                        size: 0,
                        sha256: String::new(),
                        directory: true,
                    });
                } else if entry.file_type().is_file() {
                    let e = save_file(app, entry.path(), &blobs, &logical, key)?;
                    bytes += e.size;
                    manifest.entries.push(e);
                }
                if manifest.entries.len() > 1_000_000 {
                    bail!("单个备份最多包含一百万项，请拆分目录");
                }
                progress(app, id, "backup", manifest.entries.len(), bytes, &rel)?;
            }
        }
        let manifest_bytes = serde_json::to_vec(&manifest)?;
        write_bytes(
            &staging.join("manifest.bin"),
            &manifest_bytes,
            key,
            "manifest",
        )?;
        let header = Header {
            format: "HomeNAS-Backup-v1".into(),
            id: id.into(),
            created_at: activity::now(),
            encrypted: key.is_some(),
            salt: api::strv(plan, "salt").into(),
            files: manifest.entries.iter().filter(|e| !e.directory).count(),
            bytes,
        };
        fs::remove_dir_all(&scratch)?;
        store::atomic_write(&staging.join("header.json"), &serde_json::to_vec(&header)?)?;
        fs::rename(&staging, repo.join(id))?;
        Ok(
            json!({"message":"备份完成，文件已校验","versionId":id,"files":header.files,"bytes":bytes,"applicationData":true,"rootCount":manifest.roots.len()}),
        )
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}
fn save_file(
    app: &App,
    source: &Path,
    blobs: &Path,
    logical: &str,
    key: Option<&[u8]>,
) -> Result<Entry> {
    if app.shutdown.is_cancelled() {
        bail!("服务退出，任务中断");
    }
    let before = fs::metadata(source)?;
    let blob = uuid::Uuid::new_v4().to_string();
    let dest = blobs.join(&blob);
    let (size, sha256) = transform(
        fs::File::open(source)?,
        &dest,
        key,
        logical,
        true,
        Some(app),
    )?;
    let after = fs::metadata(source)?;
    if before.len() != after.len()
        || before.modified()? != after.modified()?
        || size != before.len()
    {
        bail!("文件在备份期间发生变化，请重新备份");
    }
    Ok(Entry {
        path: logical.into(),
        blob,
        size,
        sha256,
        directory: false,
    })
}
fn write_bytes(dest: &Path, data: &[u8], key: Option<&[u8]>, aad: &str) -> Result<()> {
    transform(std::io::Cursor::new(data), dest, key, aad, true, None)?;
    Ok(())
}
fn transform(
    mut input: impl Read,
    dest: &Path,
    key: Option<&[u8]>,
    aad: &str,
    encrypt: bool,
    app: Option<&App>,
) -> Result<(u64, String)> {
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)?;
    crate::platform::secure_file(dest)?;
    let cipher = key
        .map(|k| Aes256Gcm::new_from_slice(k).map_err(|_| anyhow::anyhow!("密钥不合法")))
        .transpose()?;
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut index = 0u64;
    loop {
        if app.is_some_and(|a| a.shutdown.is_cancelled()) {
            bail!("服务退出，任务中断");
        }
        let mut buf = vec![0u8; CHUNK];
        let data = if let Some(cipher) = &cipher {
            let context = format!("{aad}:{index}");
            if encrypt {
                let mut n = 0;
                while n < CHUNK {
                    let count = input.read(&mut buf[n..])?;
                    if count == 0 {
                        break;
                    }
                    n += count;
                }
                buf.truncate(n);
                hash.update(&buf);
                size += n as u64;
                let mut nonce = [0u8; 12];
                rand::thread_rng().fill_bytes(&mut nonce);
                let encoded = cipher
                    .encrypt(
                        Nonce::from_slice(&nonce),
                        Payload {
                            msg: &buf,
                            aad: context.as_bytes(),
                        },
                    )
                    .map_err(|_| anyhow::anyhow!("备份加密失败"))?;
                out.write_all(&(encoded.len() as u32).to_le_bytes())?;
                out.write_all(&nonce)?;
                out.write_all(&encoded)?;
                if n == 0 {
                    break;
                }
                index += 1;
                continue;
            } else {
                let mut length = [0u8; 4];
                input.read_exact(&mut length).context("备份文件不完整")?;
                let length = u32::from_le_bytes(length) as usize;
                if !(16..=CHUNK + 16).contains(&length) {
                    bail!("备份数据块损坏");
                }
                let mut nonce = [0u8; 12];
                input.read_exact(&mut nonce)?;
                let mut encoded = vec![0; length];
                input.read_exact(&mut encoded)?;
                let decoded = cipher
                    .decrypt(
                        Nonce::from_slice(&nonce),
                        Payload {
                            msg: &encoded,
                            aad: context.as_bytes(),
                        },
                    )
                    .map_err(|_| anyhow::anyhow!("备份密码错误或文件损坏"))?;
                if decoded.is_empty() {
                    let mut byte = [0];
                    if input.read(&mut byte)? != 0 {
                        bail!("备份文件尾部损坏");
                    }
                    break;
                }
                decoded
            }
        } else {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            buf.truncate(n);
            buf
        };
        hash.update(&data);
        size += data.len() as u64;
        out.write_all(&data)?;
        index += 1;
    }
    out.sync_all()?;
    Ok((size, hex::encode(hash.finalize())))
}
fn read_header(version: &Path) -> Result<Header> {
    clean_absolute(&version.to_string_lossy())?;
    let path = version.join("header.json");
    clean_absolute(&path.to_string_lossy())?;
    if fs::metadata(&path)?.len() > 64 * 1024 {
        bail!("备份头过大");
    }
    let h: Header = serde_json::from_slice(&fs::read(path)?)?;
    if h.format != "HomeNAS-Backup-v1"
        || uuid::Uuid::parse_str(&h.id).is_err()
        || (h.encrypted && hex::decode(&h.salt).map_or(true, |salt| salt.len() != 16))
    {
        bail!("不是受支持的 HomeNAS 备份");
    }
    Ok(h)
}
fn read_manifest(version: &Path, key: Option<&[u8]>) -> Result<Manifest> {
    let source = version.join("manifest.bin");
    clean_absolute(&source.to_string_lossy())?;
    if fs::metadata(&source)?.len() > 256 * 1024 * 1024 {
        bail!("备份目录清单过大");
    }
    let temp = std::env::temp_dir().join(format!("homenas-manifest-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        transform(fs::File::open(source)?, &temp, key, "manifest", false, None)?;
        let m: Manifest = serde_json::from_slice(&fs::read(&temp)?)?;
        if m.entries.len() > 1_000_000 {
            bail!("备份清单项目过多");
        }
        Ok(m)
    })();
    let _ = fs::remove_file(temp);
    result
}
fn safe_join(root: &Path, relative: &str) -> Result<PathBuf> {
    if relative.is_empty() || relative.starts_with(['/', '\\']) || relative.contains('\\') {
        bail!("备份路径不合法");
    }
    for part in relative.split('/') {
        if relative == "profile/.homenas-notes-key" && part == ".homenas-notes-key" {
            continue;
        }
        paths::name(part)?;
    }
    let p = root.join(relative);
    clean_absolute(&p.to_string_lossy())?;
    if !paths::within(&p, root) {
        bail!("备份路径越界");
    }
    Ok(p)
}
fn validate_manifest(m: &Manifest) -> Result<()> {
    use std::collections::HashSet;
    let profile = [
        "profile/homenas-rust.sqlite",
        "profile/homenas-rust-notes.sqlite",
        "profile/.homenas-notes-key",
        "profile/locations.json",
    ];
    let mut seen = HashSet::new();
    let mut ids = HashSet::new();
    for (id, _) in &m.roots {
        if *id <= 0 || !ids.insert(*id) {
            bail!("备份目录编号重复或无效");
        }
    }
    for e in &m.entries {
        if !seen.insert(e.path.to_lowercase()) {
            bail!("备份清单路径重复");
        }
        if e.path.starts_with("profile/") {
            if !profile.contains(&e.path.as_str()) || e.directory {
                bail!("备份应用文件不受支持");
            }
        } else {
            let p: Vec<_> = e.path.split('/').collect();
            if p.len() < 2
                || p[0] != "files"
                || !p[1].parse::<i64>().ok().is_some_and(|id| ids.contains(&id))
                || (p.len() == 2 && !e.directory)
            {
                bail!("备份文件目录无效");
            }
            for part in &p[2..] {
                paths::name(part)?;
            }
        }
    }
    if profile.iter().any(|p| !seen.contains(*p)) {
        bail!("备份缺少必要的应用文件");
    }
    for (id, _) in &m.roots {
        if !m
            .entries
            .iter()
            .any(|e| e.path == format!("files/{id}") && e.directory)
        {
            bail!("备份缺少共享目录");
        }
    }
    Ok(())
}
fn restore(
    app: &App,
    job: &str,
    version: &Path,
    target: &Path,
    manifest: Manifest,
    key: Option<&[u8]>,
) -> Result<Value> {
    clean_absolute(&target.to_string_lossy())?;
    if fs::read_dir(target)?.next().is_some() {
        bail!("恢复目标已不为空，请重新选择空目录");
    }
    let staging = target.join(format!(".homenas-restore-{job}"));
    fs::create_dir(&staging)?;
    crate::platform::secure_file(&staging)?;
    let result = (|| {
        validate_manifest(&manifest)?;
        let mut bytes = 0;
        for (index, e) in manifest.entries.iter().enumerate() {
            if !e.path.starts_with("profile/") && !e.path.starts_with("files/") {
                bail!("备份清单路径不受支持");
            }
            let dest = safe_join(&staging, &e.path)?;
            if e.directory {
                fs::create_dir_all(&dest)?;
            } else {
                uuid::Uuid::parse_str(&e.blob).context("备份数据编号无效")?;
                let source = version.join("blobs").join(&e.blob);
                clean_absolute(&source.to_string_lossy())?;
                fs::create_dir_all(dest.parent().unwrap())?;
                let (size, hash) = transform(
                    fs::File::open(source)?,
                    &dest,
                    key,
                    &e.path,
                    false,
                    Some(app),
                )?;
                if size != e.size || hash != e.sha256 {
                    bail!("恢复文件校验失败，当前资料未修改");
                }
                bytes += size;
            }
            progress(app, job, "restore", index + 1, bytes, &e.path)?;
        }
        let profile = staging.join("profile");
        let notes = profile.join("notes");
        fs::create_dir_all(&notes)?;
        for name in [".homenas-notes-key", "homenas-rust-notes.sqlite"] {
            fs::rename(profile.join(name), notes.join(name))?;
        }
        let db = Connection::open(profile.join("homenas-rust.sqlite"))?;
        if db.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))? != 1213092435 {
            bail!("不是 HomeNAS Rust 数据库");
        }
        let check: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if check != "ok" {
            bail!("恢复数据库校验失败");
        }
        let note_db = Connection::open(notes.join("homenas-rust-notes.sqlite"))?;
        if note_db.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))? != 1213092438 {
            bail!("不是 HomeNAS Rust 笔记数据库");
        }
        let check: String = note_db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if check != "ok" {
            bail!("恢复笔记数据库校验失败");
        }
        let secret = Zeroizing::new(fs::read(notes.join(".homenas-notes-key"))?);
        let check: Vec<u8> =
            note_db.query_row("SELECT value FROM vault_meta WHERE key='check'", [], |r| {
                r.get(0)
            })?;
        if crate::notes::decrypt(&secret, &check, b"vault")? != b"HomeNAS Rust notes v1" {
            bail!("笔记密钥验证失败");
        }
        let final_dir = target.join(format!("HomeNAS-Restored-{job}"));
        // Every recovered root belongs to the recovered copy, including roots
        // whose files were not selected. Those remain offline until configured.
        let restored_ids = db
            .prepare("SELECT id FROM roots")?
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in restored_ids {
            db.execute(
                "UPDATE roots SET path=?1 WHERE id=?2",
                params![
                    final_dir
                        .join("files")
                        .join(id.to_string())
                        .to_string_lossy(),
                    id
                ],
            )?;
        }
        db.execute("DELETE FROM sessions", [])?;
        db.execute("DELETE FROM upload_sessions", [])?;
        db.execute("DELETE FROM upload_commits", [])?;
        db.execute("DELETE FROM shares", [])?;
        db.execute("DELETE FROM settings WHERE key IN ('backupPlan','backupLastAttempt','backupLastSuccess','backupProtectedRoots','protectedHistory')",[])?;
        if let Ok(raw) = db.query_row("SELECT value FROM settings WHERE key='frpc'", [], |r| {
            r.get::<_, String>(0)
        }) {
            if let Ok(mut relay) = serde_json::from_str::<Value>(&raw) {
                relay["enabled"] = json!(false);
                db.execute(
                    "UPDATE settings SET value=?1 WHERE key='frpc'",
                    [relay.to_string()],
                )?;
            }
        }
        drop(db);
        drop(note_db);
        let config = store::Config::new(&final_dir.join("profile"));
        store::atomic_write(
            &profile.join("locations.json"),
            &serde_json::to_vec_pretty(&config)?,
        )?;
        fs::write(
            staging.join("恢复说明.txt"),
            format!(
                "恢复完成。原 NAS 数据未修改。\r\n共享文件：files 文件夹\r\n完整应用数据：profile 文件夹\r\n退出正在运行的 HomeNAS 后，可使用 HomeNAS.exe --data-dir \"{}\" 启动恢复副本。\r\n未选入备份的共享目录处于离线状态，恢复副本不会引用原始共享路径。请在设置中核对。\r\n",
                final_dir.join("profile").display()
            ),
        )?;
        fs::rename(&staging, &final_dir)?;
        Ok(
            json!({"message":"恢复完成，请打开恢复说明核对资料","target":final_dir,"files":manifest.entries.len(),"bytes":bytes}),
        )
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_backup_retries_after_the_saved_interval_instead_of_spinning() {
        assert!(backup_attempt_due(0, 1_000_000, 60));
        assert!(!backup_attempt_due(1_000_000, 1_000_000 + 59 * 60_000, 60));
        assert!(backup_attempt_due(1_000_000, 1_000_000 + 60 * 60_000, 60));
        assert!(!backup_attempt_due(10_000, 0, 0));
    }

    #[test]
    fn source_fingerprint_detects_tree_changes() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        let plan = json!({"rootIds":[1]});
        let initial = {
            let s = f.app.store.lock().unwrap();
            source_fingerprint(&plan, &s)?
        };
        fs::create_dir(f.root.join("nested"))?;
        fs::write(f.root.join("nested/new.txt"), b"new file")?;
        let changed = {
            let s = f.app.store.lock().unwrap();
            source_fingerprint(&plan, &s)?
        };
        assert_ne!(initial, changed);
        let unchanged = {
            let s = f.app.store.lock().unwrap();
            source_fingerprint(&plan, &s)?
        };
        assert_eq!(changed, unchanged);
        Ok(())
    }
    #[test]
    fn explicit_excluded_paths_must_be_nested_in_selected_roots() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        let excluded = f.root.join("skip-this");
        fs::create_dir(&excluded)?;
        let s = f.app.store.lock().unwrap();
        let values = json!([excluded.to_string_lossy()]);
        let paths = parse_excluded_paths(&values, &[1], &s)?;
        assert_eq!(paths.len(), 1);
        let outside = tempfile::tempdir()?;
        assert!(
            parse_excluded_paths(&json!([outside.path().to_string_lossy()]), &[1], &s).is_err()
        );
        assert!(parse_excluded_paths(&json!([f.root.to_string_lossy()]), &[1], &s).is_err());
        Ok(())
    }
    #[test]
    fn encrypted_roundtrip_rejects_wrong_password_and_tampering() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let key = derive("A long backup password", b"test-salt");
        let path = temp.path().join("blob");
        let data = vec![42; CHUNK + 37];
        write_bytes(&path, &data, Some(&key), "files/1/example")?;
        assert!(!fs::read(&path)?.windows(32).any(|w| w == [42; 32]));
        let output = temp.path().join("output");
        let (size, _) = transform(
            fs::File::open(&path)?,
            &output,
            Some(&key),
            "files/1/example",
            false,
            None,
        )?;
        assert_eq!(size, data.len() as u64);
        assert_eq!(fs::read(output)?, data);
        assert!(
            transform(
                fs::File::open(&path)?,
                &temp.path().join("wrong"),
                Some(&[0; 32]),
                "files/1/example",
                false,
                None
            )
            .is_err()
        );
        assert!(
            transform(
                fs::File::open(&path)?,
                &temp.path().join("path"),
                Some(&key),
                "files/2/example",
                false,
                None
            )
            .is_err()
        );
        let mut bytes = fs::read(&path)?;
        bytes.truncate(bytes.len() - 10);
        fs::write(&path, bytes)?;
        assert!(
            transform(
                fs::File::open(path)?,
                &temp.path().join("truncated"),
                Some(&key),
                "files/1/example",
                false,
                None
            )
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn backup_restores_files_accounts_and_encrypted_notes_without_touching_originals() -> Result<()>
    {
        let f = crate::test_support::Fixture::new()?;
        let temp = tempfile::tempdir()?;
        let dest = temp.path().join("backup");
        fs::create_dir(&dest)?;
        let unselected = temp.path().join("unselected");
        fs::create_dir(&unselected)?;
        fs::write(unselected.join("private.txt"), b"not backed up")?;
        let plan = {
            let s = f.app.store.lock().unwrap();
            s.db.execute(
                "INSERT INTO roots(id,name,path) VALUES(99,'Unselected',?1)",
                [unselected.to_string_lossy().as_ref()],
            )?;
            assert!(repository(&f.app, &s, &f.root.to_string_lossy()).is_err());
            save_plan(
                &f.app,
                &s,
                &json!({"target":dest,"rootIds":[1],"enabled":false}),
            )?
        };
        assert_eq!(plan["intervalMinutes"], 60);
        assert_eq!(
            plan["excludedDirs"],
            json!([".git", "node_modules", ".venv"])
        );
        let id = uuid::Uuid::new_v4().to_string();
        create(&f.app, &id, &plan, None)?;
        let version = dest.join("HomeNAS-Backups").join(&id);
        let manifest = read_manifest(&version, None)?;
        let target = temp.path().join("recovered");
        fs::create_dir(&target)?;
        let result = restore(&f.app, "test-restore", &version, &target, manifest, None)?;
        let recovered = PathBuf::from(result["target"].as_str().unwrap());
        assert_eq!(fs::read(recovered.join("files/1/readme.txt"))?, b"original");
        assert_eq!(fs::read(f.root.join("readme.txt"))?, b"original");
        let restored = App::open(recovered.join("profile"), true, None)?;
        let unselected_copy: String = restored.store.lock().unwrap().db.query_row(
            "SELECT path FROM roots WHERE id=99",
            [],
            |r| r.get(0),
        )?;
        assert!(crate::paths::within(
            &PathBuf::from(&unselected_copy),
            &recovered
        ));
        assert!(!PathBuf::from(&unselected_copy).exists());
        assert_eq!(fs::read(unselected.join("private.txt"))?, b"not backed up");
        assert_eq!(
            restored
                .store
                .lock()
                .unwrap()
                .db
                .query_row("SELECT count(*) FROM users", [], |r| r.get::<_, i64>(0))?,
            2
        );
        assert!(safe_join(&target, "files/../../escape").is_err());
        assert!(safe_join(&target, "C:/escape").is_err());
        let s = f.app.store.lock().unwrap();
        assert!(
            api(
                &f.app,
                &s,
                &f.owner,
                "GET",
                &["api", "backups"],
                &json!({}),
                false
            )
            .is_err()
        );
        assert!(
            api(
                &f.app,
                &s,
                &f.member,
                "GET",
                &["api", "backups"],
                &json!({}),
                true
            )
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn local_backup_plan_ignores_legacy_quark_settings() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        let temp = tempfile::tempdir()?;
        let dest = temp.path().join("backup");
        fs::create_dir(&dest)?;
        let s = f.app.store.lock().unwrap();
        let plan = save_plan(
            &f.app,
            &s,
            &json!({"target":dest,"rootIds":[1],"quarkEnabled":true,"quarkFolder":"HomeNAS-Backups","bandwidthKbps":512}),
        )?;
        assert_eq!(
            plan["target"],
            fs::canonicalize(&dest)?.to_string_lossy().to_string()
        );
        assert_eq!(plan["enabled"], false);
        assert!(plan["quarkEnabled"].is_null());
        Ok(())
    }

    #[test]
    fn exclusions_can_change_while_backup_work_is_busy() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        let s = f.app.store.lock().unwrap();
        store::set_setting(&s, "backupPlan", &json!({"rootIds":[1]}))?;
        f.app.work_busy.store(true, Ordering::Release);
        let exclusions = api(
            &f.app,
            &s,
            &f.owner,
            "PUT",
            &["api", "backups", "exclusions"],
            &json!({"excludedDirs":[".git","node_modules"]}),
            true,
        )?;
        let crate::api::Reply::Json(200, body, _) = exclusions else {
            panic!("expected a JSON success response");
        };
        assert_eq!(
            body["plan"]["excludedDirs"],
            json!([".git", "node_modules"])
        );
        assert_eq!(
            store::setting(&s, "backupPlan", json!({}))["excludedDirs"],
            json!([".git", "node_modules"])
        );
        Ok(())
    }
    #[test]
    fn cloud_only_backup_plans_are_rejected() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        let s = f.app.store.lock().unwrap();
        assert!(save_plan(
            &f.app,
            &s,
            &json!({"target":"","rootIds":[1],"quarkEnabled":true,"quarkFolder":"夸克网盘/cloud","quarkFolderFid":"cloud-fid","bandwidthKbps":128}),
        ).is_err());
        Ok(())
    }
}
