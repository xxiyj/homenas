use crate::{
    paths,
    store::{self, App, Store, User},
};
use anyhow::{Context, Result, bail};
use rusqlite::params;
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::Arc};
mod file_operation;
#[cfg(test)]
mod tests;
pub struct ContextData {
    pub method: String,
    pub path: String,
    pub query: Value,
    pub body: Value,
    pub cookie: String,
    pub local: bool,
    pub origin: String,
    pub source: String,
}
pub enum Reply {
    Json(u16, Value, Option<String>),
    File(PathBuf, bool),
    Thumbnail(crate::photos::Thumbnail),
    FrpcConnectionTest(crate::components::FrpcConnectionTest),
    PasswordCheck(crate::security::PasswordCheck, Option<String>),
    FileOperation(file_operation::FileOperation),
    UploadCommit(crate::uploads::UploadCommit),
    Archive(crate::archive::Archive),
    Download(fs::File, String),
    CloudDownload(String, String, String),
    ShareForm(bool),
}
pub fn ok(v: Value) -> Result<Reply> {
    Ok(Reply::Json(200, v, None))
}
pub fn strv<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
pub fn num(v: &Value, k: &str, default: i64) -> i64 {
    v[k].as_i64()
        .or_else(|| v[k].as_str().and_then(|s| s.parse().ok()))
        .unwrap_or(default)
}
pub fn dispatch(app: &Arc<App>, s: &mut Store, c: ContextData) -> Result<Reply> {
    let p = c.path.trim_matches('/').split('/').collect::<Vec<_>>();
    let m = c.method.as_str();
    let b = &c.body;
    let q = &c.query;
    if c.path == "/api/setup/status" {
        return ok(
            json!({"native":true,"needsSetup":!store::has_owner(s),"instanceId":s.instance,"dataDir":if c.local && !store::has_owner(s) {Some(&s.config.database_dir)}else{None}}),
        );
    }
    if c.path == "/api/setup" && m == "POST" {
        if !c.local {
            bail!("403:首次初始化只能在 NAS 本机完成");
        }
        if store::has_owner(s) {
            bail!("409:已经完成初始化");
        }
        credentials(b)?;
        let root = paths::validate_root(s, strv(b, "rootPath"))?;
        let password = bcrypt::hash(strv(b, "password"), 12)?;
        if !app.testing {
            crate::platform::autostart(b["autostart"].as_bool().unwrap_or(true))?;
        }
        let tx = s.db.transaction()?;
        tx.execute(
            "INSERT INTO users(username,password_hash,role) VALUES(?1,?2,'owner')",
            params![strv(b, "username").trim(), password],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO roots(name,path) VALUES(?1,?2)",
            params![
                if strv(b, "rootName").trim().is_empty() {
                    "家庭文件"
                } else {
                    strv(b, "rootName").trim()
                },
                root.to_string_lossy()
            ],
        )?;
        tx.commit()?;
        s.config.lan = true;
        s.config.autostart = b["autostart"].as_bool().unwrap_or(true) && !app.testing;
        app.save(&s.config)?;
        app.rebind.notify_one();
        app.index.notify_one();
        let u = store::user_by_id(s, id)?;
        let token = store::session(s, &u)?;
        return Ok(Reply::Json(201, json!({"user":u}), Some(token)));
    }
    if c.path.starts_with("/api/setup/storage/") {
        if m != "POST" {
            bail!("405:请使用 POST 执行初始化存储操作");
        }
        if !c.local || store::has_owner(s) {
            bail!("403:仅允许本机首次设置");
        }
        let target = PathBuf::from(strv(b, "path")).join("HomeNAS-Rust");
        if !target.is_absolute() {
            bail!("请选择绝对路径");
        }
        if target.join("homenas-rust.sqlite").exists() || target.join("homenas.sqlite").exists() {
            bail!("目标包含数据库；新版只创建独立数据，请选择空目录");
        }
        if c.path.ends_with("inspect") {
            return ok(json!({"existing":false,"dataDir":target,"missingRoots":[]}));
        }
        let old = s.instance.clone();
        relocate(
            app,
            s,
            &json!({"databaseDir":target,"thumbnailDir":target.join("thumbnails"),"cacheDir":target.join("cache"),"notesDir":target.join("notes")}),
        )?;
        return ok(json!({"instanceId":old,"restarting":true}));
    }
    if c.path == "/api/auth/login" && m == "POST" {
        let username = strv(b, "username").trim();
        return Ok(Reply::PasswordCheck(
            crate::security::PasswordCheck::prepare(s, &c.source, username, strv(b, "password"))?,
            None,
        ));
    }
    if c.path == "/api/host/folders" && !store::has_owner(s) && c.local {
        return folders(q);
    }
    if p.first() == Some(&"share") && p.len() == 2 {
        return crate::shares::access(s, &c, p[1]);
    }
    let u = store::authenticate(s, &c.cookie).map_err(|_| anyhow::anyhow!("401:请先登录"))?;
    if p.get(1) == Some(&"backups") {
        return crate::backup::api(app, s, &u, m, &p, b, c.local);
    }
    if p.get(1) == Some(&"cloud") {
        return crate::cloud::api(app, s, &u, m, &p, b, q, c.local);
    }
    if p.get(1) == Some(&"activity") {
        return crate::activity::api(s, &u, m, &p, b);
    }
    if p.get(1) == Some(&"files") && p.len() == 4 && p[3] == "archive" && m == "GET" {
        return Ok(Reply::Archive(crate::archive::Archive::prepare(
            s,
            &u,
            p[2].parse()?,
            q,
        )?));
    }
    if p.get(1) == Some(&"bookmarks") {
        return crate::bookmarks::api(s, &u, m, &p, b);
    }
    if p.get(1) == Some(&"uploads") {
        return crate::uploads::api(app, s, &u, m, &p, b);
    }
    if c.path == "/api/testing/shutdown" && m == "POST" && app.testing && c.local {
        u.owner()?;
        app.shutdown.cancel();
        return ok(json!({"ok":true}));
    }
    if c.path == "/api/storage/analysis" && m == "GET" {
        return crate::storage_analysis::analyze(s, &u, q);
    }
    match c.path.as_str() {
        "/api/auth/me" => return ok(json!({"user":u})),
        "/api/auth/password" if m == "POST" => {
            validate_password(strv(b, "newPassword"))?;
            return Ok(Reply::PasswordCheck(
                crate::security::PasswordCheck::prepare(
                    s,
                    &c.source,
                    &u.username,
                    strv(b, "currentPassword"),
                )?,
                Some(strv(b, "newPassword").into()),
            ));
        }
        "/api/auth/logout" if m == "POST" => {
            for t in c
                .cookie
                .split(';')
                .filter_map(|x| x.trim().strip_prefix("homenas_rust="))
            {
                s.db.execute("DELETE FROM sessions WHERE token_hash=?1", [store::hash(t)])?;
            }
            return Ok(Reply::Json(200, json!({"ok":true}), Some(String::new())));
        }
        "/api/host/folders" => {
            u.owner()?;
            if !c.local {
                bail!("403:浏览主机目录只能在 NAS 本机操作");
            }
            return folders(q);
        }
        "/api/system" => {
            let mut roots = store::roots(s, &u)?;
            for root in &mut roots {
                let id = root["id"].as_i64().unwrap_or_default();
                let path: String =
                    s.db.query_row("SELECT path FROM roots WHERE id=?1", [id], |r| r.get(0))?;
                let directory = PathBuf::from(path);
                let online = directory.is_dir();
                let (total, available, disk_id) =
                    crate::platform::disk_space(&directory).unwrap_or_default();
                let (indexed_files, indexed_bytes): (i64, i64) = s.db.query_row(
                    "SELECT count(*),coalesce(sum(size),0) FROM file_names WHERE root_id=?1 AND type='file'", [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                root["photoSource"] = json!(crate::photos::source(s, id));
                root["health"] = json!({"online":online,"totalBytes":total,"availableBytes":available,"diskId":disk_id,"indexedFiles":indexed_files,"indexedBytes":indexed_bytes});
            }
            let visible = crate::photos::visible(s, &u)?;
            let count = crate::photos::count(s, &visible)?;
            let frpc = store::setting(s, "frpc", json!({}));
            return ok(
                json!({"native":true,"user":u,"roots":roots,"photoCount":count,"indexing":app.indexing.load(std::sync::atomic::Ordering::Relaxed),"uptimeSeconds":app.started.elapsed().as_secs(),"photoLocationsConfigured":!store::setting(s,"photoLocations",json!([])).as_array().unwrap().is_empty(),"relay":{"configured":!strv(&frpc,"publicUrl").is_empty(),"publicUrl":frpc["publicUrl"]}}),
            );
        }
        "/api/system/diagnostics" => {
            u.owner()?;
            return ok(
                json!({"native":true,"indexing":app.indexing.load(std::sync::atomic::Ordering::Relaxed),"instanceId":s.instance,"integrity":s.db.query_row("PRAGMA quick_check",[],|r|r.get::<_,String>(0))?,"components":crate::components::status(app, s)}),
            );
        }
        "/api/roots" if m == "GET" => return ok(json!({"roots":store::roots(s,&u)?})),
        "/api/roots" | "/api/roots/batch" if m == "POST" => {
            u.owner()?;
            if !c.local {
                bail!("403:添加共享目录只能在 NAS 本机操作");
            }
            let inputs = if c.path.ends_with("batch") {
                b["folders"].as_array().context("缺少文件夹列表")?.clone()
            } else {
                vec![b.clone()]
            };
            if inputs.is_empty() || inputs.len() > 100 {
                bail!("请选择 1–100 个目录");
            }
            let mut validated = vec![];
            let mut seen = std::collections::HashSet::new();
            for v in &inputs {
                let path = paths::validate_root(s, strv(v, "rootPath"))?;
                let key = paths::norm(&path);
                if !seen.insert(key.clone()) {
                    bail!("目录重复");
                }
                let exists =
                    s.db.prepare("SELECT path FROM roots")?
                        .query_map([], |r| r.get::<_, String>(0))?
                        .collect::<rusqlite::Result<Vec<_>>>()?
                        .into_iter()
                        .any(|x| paths::norm(std::path::Path::new(&x)) == key);
                if exists {
                    bail!("目录已经共享");
                }
                let name = if strv(v, "name").trim().is_empty() {
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                } else {
                    strv(v, "name").chars().take(60).collect()
                };
                validated.push((path, name));
            }
            let tx = s.db.transaction()?;
            let mut added = vec![];
            for (path, name) in validated {
                tx.execute(
                    "INSERT INTO roots(name,path) VALUES(?1,?2)",
                    params![name, path.to_string_lossy()],
                )?;
                added.push(json!({"id":tx.last_insert_rowid(),"name":name,"path":path,"canWrite":true,"canDelete":true}));
            }
            tx.commit()?;
            app.index.notify_one();
            return Ok(Reply::Json(
                201,
                if c.path.ends_with("batch") {
                    json!({"roots":added})
                } else {
                    json!({"root":added[0]})
                },
                None,
            ));
        }
        "/api/users" if m == "GET" => {
            u.owner()?;
            let users=s.db.prepare("SELECT id,username,role FROM users ORDER BY id")?.query_map([],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"username":r.get::<_,String>(1)?,"role":r.get::<_,String>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let grants=s.db.prepare("SELECT user_id,root_id,can_write,can_delete FROM root_permissions")?.query_map([],|r|Ok(json!({"user_id":r.get::<_,i64>(0)?,"root_id":r.get::<_,i64>(1)?,"can_write":r.get::<_,bool>(2)?,"can_delete":r.get::<_,bool>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
            return ok(json!({"users":users,"grants":grants,"roots":store::roots(s,&u)?}));
        }
        "/api/users" if m == "POST" => {
            u.owner()?;
            credentials(b)?;
            let password = bcrypt::hash(strv(b, "password"), 12)?;
            let tx = s.db.transaction()?;
            tx.execute(
                "INSERT INTO users(username,password_hash,role) VALUES(?1,?2,'member')",
                params![strv(b, "username").trim(), password],
            )?;
            let id = tx.last_insert_rowid();
            grants(&tx, id, b)?;
            tx.commit()?;
            return Ok(Reply::Json(
                201,
                json!({"user":store::user_by_id(s,id)?}),
                None,
            ));
        }
        "/api/files" => return files(app, s, &u, q),
        "/api/files/search" => {
            let term = strv(q, "q").to_lowercase();
            let offset = num(q, "offset", 0).clamp(0, 100_000) as usize;
            let limit = num(q, "limit", 100).clamp(1, 100) as usize;
            if term.chars().count() < 2 {
                return ok(json!({"items":[],"hasMore":false,"nextOffset":0,"status":"ready"}));
            }
            let roots = store::roots(s, &u)?;
            let mut items = vec![];
            let mut skipped = 0;
            for root in roots {
                let id = root["id"].as_i64().unwrap();
                let r = store::permission(s, &u, id, false, false)?;
                let mut st=s.db.prepare("SELECT relative_path,name,type,size FROM file_names WHERE root_id=?1 AND instr(name_fold,?2)>0 ORDER BY relative_path")?;
                for row in st.query_map(params![id, term], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                    ))
                })? {
                    let (path, name, kind, size) = row?;
                    if paths::resolve(s, &r, &path, false).is_ok_and(|path| path.exists()) {
                        if skipped < offset {
                            skipped += 1;
                            continue;
                        }
                        items.push(json!({"rootId":id,"rootName":root["name"],"path":path,"name":name,"type":kind,"size":size}));
                    }
                    if items.len() > limit {
                        break;
                    }
                }
                if items.len() > limit {
                    break;
                }
            }
            let more = items.len() > limit;
            items.truncate(limit);
            return ok(
                json!({"nextOffset":offset+items.len(),"hasMore":more,"items":items,"status":if app.indexing.load(std::sync::atomic::Ordering::Relaxed){"indexing"}else{"ready"}}),
            );
        }
        "/api/shares" if m == "POST" => {
            let id = num(b, "rootId", 0);
            let root = store::permission(s, &u, id, false, false)?;
            let target = paths::resolve(s, &root, strv(b, "path"), false)?;
            if !target.is_file() && !target.is_dir() {
                bail!("分享目标不存在");
            }
            let token = store::token();
            let expiry =
                chrono::Utc::now().timestamp_millis() + num(b, "hours", 24).clamp(1, 720) * 3600000;
            let share_code = strv(b, "code");
            if !share_code.is_empty()
                && (!(6..=64).contains(&share_code.len())
                    || share_code.chars().any(char::is_control))
            {
                bail!("提取码须为 6 至 64 字节");
            }
            if !(0..=100000).contains(&num(b, "maxVisits", 0)) {
                bail!("访问次数不合法");
            }
            s.db.execute("INSERT INTO shares(token_hash,root_id,relative_path,expires_at,created_by) VALUES(?1,?2,?3,?4,?5)",params![store::hash(&token),id,strv(b,"path"),expiry,u.id])?;
            crate::shares::configure(s, &token, b)?;
            let remote = store::setting(s, "frpc", json!({}));
            let origin = if strv(&remote, "publicUrl").starts_with("https://") {
                strv(&remote, "publicUrl")
            } else {
                &c.origin
            };
            return ok(
                json!({"url":format!("{}/share/{token}",origin.trim_end_matches('/')),"expiresAt":expiry}),
            );
        }
        _ => {}
    }
    if p.get(1) == Some(&"recycle") {
        let reply = crate::recycle::api(s, &u, m, &p[1..], b)?;
        if m != "GET" {
            app.index.notify_one();
        }
        return Ok(reply);
    }
    if p.get(1) == Some(&"shares") {
        if m == "GET" && p.len() == 2 {
            let mut items = vec![];
            let mut query=s.db.prepare("SELECT token_hash,root_id,relative_path,expires_at,created_by FROM shares WHERE created_by=?1 OR ?2='owner' ORDER BY expires_at DESC")?;
            for row in query.query_map(params![u.id, u.role], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })? {
                let (id, root, path, expiry, creator) = row?;
                if store::permission(s, &u, root, false, false).is_ok() {
                    items.push(json!({"id":id,"rootId":root,"path":path,"expiresAt":expiry,"createdBy":creator,"policy":crate::shares::policy(s,&id)}));
                }
            }
            return ok(json!({"items":items}));
        }
        if m == "DELETE" && p.len() == 3 {
            s.db.execute(
                "DELETE FROM shares WHERE token_hash=?1 AND (created_by=?2 OR ?3='owner')",
                params![p[2], u.id, u.role],
            )?;
            return ok(json!({"ok":true}));
        }
    }
    if p.get(1) == Some(&"users") && p.len() >= 3 {
        u.owner()?;
        let id: i64 = p[2].parse()?;
        let person = store::user_by_id(s, id).map_err(|_| anyhow::anyhow!("404:成员不存在"))?;
        if person.role == "owner" {
            bail!("不能修改所有者账号");
        }
        if m == "DELETE" && p.len() == 3 {
            s.db.execute("DELETE FROM users WHERE id=?1", [id])?;
        } else if m == "PUT" && p.len() == 4 && p.get(3) == Some(&"access") {
            let tx = s.db.transaction()?;
            tx.execute("DELETE FROM root_permissions WHERE user_id=?1", [id])?;
            grants(&tx, id, b)?;
            tx.commit()?;
        } else if m == "PUT" && p.len() == 4 && p.get(3) == Some(&"password") {
            change_password(s, id, strv(b, "newPassword"), false)?;
            crate::security::clear_account(s, &person.username)?;
        } else {
            bail!("404:接口不存在");
        }
        return ok(json!({"ok":true}));
    }
    if p.get(1) == Some(&"roots") && p.len() == 3 && m == "DELETE" {
        u.owner()?;
        let id: i64 = p[2].parse()?;
        s.db.execute("DELETE FROM roots WHERE id=?1", [id])?;
        app.index.notify_one();
        return ok(json!({"ok":true}));
    }
    if p.get(1) == Some(&"files") && p.len() == 4 {
        let id: i64 = p[2].parse()?;
        let action = p[3];
        if matches!(action, "copy" | "move") && m == "POST" {
            return Ok(Reply::FileOperation(
                file_operation::FileOperation::prepare(s, &u, id, b, action == "move")?,
            ));
        }
        let write = matches!(action, "mkdir" | "rename");
        let delete = matches!(action, "item" | "rename");
        let root = store::permission(s, &u, id, write, delete)?;
        let rel = if m == "GET" || m == "HEAD" || m == "DELETE" {
            strv(q, "path")
        } else {
            strv(b, "path")
        };
        let path = paths::resolve(s, &root, rel, delete)?;
        match (action, m) {
            ("download", "GET" | "HEAD") => return Ok(Reply::File(path, true)),
            ("preview", "GET" | "HEAD") => return Ok(Reply::File(path, false)),
            ("mkdir", "POST") => {
                paths::name(strv(b, "name"))?;
                let dst = paths::resolve(
                    s,
                    &root,
                    &format!("{}/{}", rel, strv(b, "name")).trim_start_matches('/'),
                    true,
                )?;
                fs::create_dir(dst)?;
            }
            ("rename", "PATCH") => {
                if rel.is_empty() {
                    bail!("不能重命名共享目录");
                }
                paths::name(strv(b, "name"))?;
                let dst = path.with_file_name(strv(b, "name"));
                if paths::protected(s, &dst, true) || dst.exists() {
                    bail!("目标已存在或为保护路径");
                }
                fs::rename(path, dst)?;
            }
            ("item", "DELETE") => {
                if rel.is_empty() {
                    bail!("不能删除共享目录");
                }
                crate::recycle::put(s, &u, id, rel)?;
            }
            _ => bail!("404:接口不存在"),
        };
        app.index.notify_one();
        return ok(json!({"ok":true}));
    }
    if p.get(1) == Some(&"notes") {
        return ok(crate::notes::api(s, &u, m, &p[1..], q, b)?);
    }
    if p.get(1) == Some(&"photos")
        || p.get(1) == Some(&"albums")
        || p.get(1) == Some(&"people")
        || p.get(1) == Some(&"smart-albums")
        || p.get(1) == Some(&"photo-ai")
        || p.get(1) == Some(&"photo-faces")
    {
        return crate::photos::api(app, s, &u, m, &p[1..], q, b);
    }
    if p.get(1) == Some(&"settings") {
        return settings(app, s, &u, m, &p[2..], b, c.local);
    }
    bail!("404:接口尚未实现")
}
fn credentials(b: &Value) -> Result<()> {
    let name = strv(b, "username").trim();
    if !(2..=32).contains(&name.chars().count())
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || "_.-".contains(c))
    {
        bail!("账号须为 2–32 位字母、数字或 _.-");
    }
    validate_password(strv(b, "password"))
}
fn validate_password(password: &str) -> Result<()> {
    if password.chars().count() < 10 || password.len() > 72 {
        bail!("密码至少 10 位且不超过 72 字节");
    }
    Ok(())
}
fn change_password(
    s: &mut Store,
    id: i64,
    password: &str,
    keep_current: bool,
) -> Result<Option<String>> {
    validate_password(password)?;
    let hash = bcrypt::hash(password, 12)?;
    change_password_hash(s, id, &hash, keep_current)
}
fn change_password_hash(
    s: &mut Store,
    id: i64,
    hash: &str,
    keep_current: bool,
) -> Result<Option<String>> {
    let token = keep_current.then(store::token);
    let tx = s.db.transaction()?;
    tx.execute(
        "UPDATE users SET password_hash=?1 WHERE id=?2",
        params![hash, id],
    )?;
    tx.execute("DELETE FROM sessions WHERE user_id=?1", [id])?;
    if let Some(token) = &token {
        tx.execute(
            "INSERT INTO sessions VALUES(?1,?2,?3)",
            params![
                store::hash(token),
                id,
                chrono::Utc::now().timestamp_millis() + 604800000
            ],
        )?;
    }
    tx.commit()?;
    Ok(token)
}
pub fn finish_password(
    app: &App,
    check: crate::security::PasswordCheck,
    new_password: Option<String>,
) -> Result<Reply> {
    let identity = check.identity();
    let new_password = new_password.map(zeroize::Zeroizing::new);
    let u = check.verify(app).map_err(|e| {
        if new_password.is_some() && e.to_string() == "401:账号或密码错误" {
            anyhow::anyhow!("400:当前密码不正确")
        } else {
            e
        }
    })?;
    let hash = new_password
        .as_ref()
        .map(|p| bcrypt::hash(p, 12))
        .transpose()?;
    let mut s = app.store.lock().unwrap();
    if store::user_by_id(&s, u.id)?.uuid != u.uuid {
        bail!("401:账号已变更");
    }
    let current_hash: String =
        s.db.query_row("SELECT password_hash FROM users WHERE id=?1", [u.id], |r| {
            r.get(0)
        })?;
    if identity.as_ref() != Some(&(s.instance.clone(), current_hash)) {
        bail!("401:账号或密码已变更");
    }
    if let Some(hash) = hash {
        let token = change_password_hash(&mut s, u.id, &hash, true)?;
        crate::security::clear_account(&s, &u.username)?;
        return Ok(Reply::Json(200, json!({"ok":true}), token));
    }
    let token = store::session(&s, &u)?;
    Ok(Reply::Json(200, json!({"user":u}), Some(token)))
}
fn grants(tx: &rusqlite::Transaction, id: i64, b: &Value) -> Result<()> {
    if let Some(rows) = b["grants"].as_array() {
        for g in rows {
            tx.execute("INSERT INTO root_permissions(user_id,root_id,can_write,can_delete) VALUES(?1,?2,?3,?4)",params![id,num(g,"rootId",0),g["canWrite"].as_bool().unwrap_or(false),g["canDelete"].as_bool().unwrap_or(false)])?;
        }
    }
    Ok(())
}
fn folders(q: &Value) -> Result<Reply> {
    let text = strv(q, "path");
    if text.is_empty() {
        let mut folders = vec![];
        for letter in 'A'..='Z' {
            let p = format!("{letter}:\\");
            if std::path::Path::new(&p).is_dir() {
                folders.push(json!({"name":p,"path":p}));
            }
        }
        return ok(json!({"path":"","parent":null,"folders":folders}));
    }
    let p = PathBuf::from(text);
    if !p.is_absolute() || paths::reparse(&p)? {
        bail!("无效的文件夹路径");
    }
    let mut folders = vec![];
    for entry in fs::read_dir(&p)? {
        let e = entry?;
        if e.path().is_dir() && !paths::reparse(&e.path())? {
            let n = e.file_name().to_string_lossy().into_owned();
            if paths::name(&n).is_ok() {
                folders.push(json!({"name":n,"path":e.path()}));
            }
        }
    }
    folders.sort_by(|a, b| natord::compare(strv(a, "name"), strv(b, "name")));
    ok(json!({"path":p,"parent":p.parent(),"folders":folders}))
}
fn files(app: &Arc<App>, s: &Store, u: &User, q: &Value) -> Result<Reply> {
    let id = num(q, "rootId", 0);
    let root = store::permission(s, u, id, false, false)?;
    let rel = strv(q, "path");
    let path = paths::resolve(s, &root, rel, false)?;
    let mut items = vec![];
    let filter = strv(q, "q").to_lowercase();
    for e in fs::read_dir(&path)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if paths::name(&name).is_err() || !name.to_lowercase().contains(&filter) {
            continue;
        }
        let relative = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if paths::resolve(s, &root, &relative, false).is_err() {
            continue;
        }
        let meta = e.metadata()?;
        items.push(json!({"name":name,"path":relative,"type":if meta.is_dir(){"folder"}else{"file"},"size":meta.len(),"modifiedAt":meta.modified().ok().map(chrono::DateTime::<chrono::Utc>::from).map(|x|x.to_rfc3339()),"extension":e.path().extension().map(|x|x.to_string_lossy().to_lowercase()).unwrap_or_default()}));
    }
    if items.iter().any(|item| item["type"] == "folder") {
        let sizes = visible_folder_sizes(s, id, rel)?;
        for item in &mut items {
            if item["type"] == "folder" {
                if let Some(size) = item["name"].as_str().and_then(|name| sizes.get(name)) {
                    item["size"] = json!(size);
                }
            }
        }
    }
    let descending = strv(q, "direction") == "desc";
    let sort = strv(q, "sort");
    items.sort_by(|a, b| {
        (strv(a, "type") != "folder")
            .cmp(&(strv(b, "type") != "folder"))
            .then_with(|| {
                let order = match sort {
                    "size" => a["size"].as_u64().cmp(&b["size"].as_u64()),
                    "date" => strv(a, "modifiedAt").cmp(strv(b, "modifiedAt")),
                    _ => natord::compare(strv(a, "name"), strv(b, "name")),
                }
                .then_with(|| natord::compare(strv(a, "name"), strv(b, "name")));
                if descending { order.reverse() } else { order }
            })
    });
    let total = items.len();
    let page = num(q, "page", 0).max(0) as usize;
    let limit = num(q, "limit", 100).clamp(1, 500) as usize;
    let name: String =
        s.db.query_row("SELECT name FROM roots WHERE id=?1", [id], |r| r.get(0))?;
    ok(
        json!({"root":{"id":id,"name":name},"path":rel,"items":items.into_iter().skip(page.saturating_mul(limit)).take(limit).collect::<Vec<_>>(),"total":total,"page":page,"limit":limit,"indexing":app.indexing.load(std::sync::atomic::Ordering::Relaxed)}),
    )
}

fn visible_folder_sizes(
    s: &Store,
    root_id: i64,
    relative: &str,
) -> Result<std::collections::HashMap<String, u64>> {
    let mut sizes = std::collections::HashMap::new();
    let prefix = if relative.is_empty() {
        String::new()
    } else {
        format!("{relative}/")
    };
    let rows = if relative.is_empty() {
        s.db.prepare_cached(
            "SELECT CASE WHEN instr(relative_path,'/')=0 THEN relative_path ELSE substr(relative_path,1,instr(relative_path,'/')-1) END,SUM(size) FROM file_names WHERE root_id=?1 AND type='file' GROUP BY 1",
        )?
        .query_map([root_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        // Slash sorts before every valid filename character. Incrementing it to `0`
        // gives an exclusive B-tree bound for all paths under this directory.
        let upper = format!("{relative}0");
        s.db.prepare_cached(
            "WITH descendants AS (SELECT substr(relative_path,?2) AS tail,size FROM file_names WHERE root_id=?1 AND type='file' AND relative_path>=?3 AND relative_path<?4) SELECT CASE WHEN instr(tail,'/')=0 THEN tail ELSE substr(tail,1,instr(tail,'/')-1) END,SUM(size) FROM descendants GROUP BY 1",
        )?
        .query_map(
            rusqlite::params![root_id, prefix.chars().count() as i64 + 1, prefix, upper],
            |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (path, size) in rows {
        if paths::name(&path).is_err() {
            continue;
        }
        sizes.insert(path, size.max(0) as u64);
    }
    Ok(sizes)
}
fn settings(
    app: &Arc<App>,
    s: &mut Store,
    u: &User,
    m: &str,
    p: &[&str],
    b: &Value,
    local: bool,
) -> Result<Reply> {
    let key = p.first().copied().unwrap_or("");
    if m != "GET" || !matches!(key, "webdav") {
        u.owner()?;
    }
    match key {
        "native" => {
            if m == "PUT" {
                if !local {
                    bail!("403:请在本机配置 Windows 启动和网络");
                }
                let enabled = b["autostart"].as_bool().unwrap_or(s.config.autostart);
                let port = num(b, "port", s.config.port as i64);
                if !(1..=65535).contains(&port) {
                    bail!("端口须为 1–65535");
                }
                if port as u16 != s.config.port {
                    let _probe = std::net::TcpListener::bind((
                        if b["lan"].as_bool().unwrap_or(s.config.lan) {
                            "0.0.0.0"
                        } else {
                            "127.0.0.1"
                        },
                        port as u16,
                    ))
                    .context("该端口已被占用，请选择其他端口")?;
                }
                if !app.testing {
                    crate::platform::autostart(enabled)?;
                }
                s.config.autostart = enabled;
                s.config.lan = b["lan"].as_bool().unwrap_or(s.config.lan);
                s.config.port = port as u16;
                app.save(&s.config)?;
                app.rebind.notify_one();
            }
            return ok(
                json!({"autostart":s.config.autostart,"lan":s.config.lan,"port":s.config.port,"dataDir":s.config.database_dir,"components":crate::components::status(app, s),"version":env!("CARGO_PKG_VERSION")}),
            );
        }
        "firewall" => {
            if !local || m != "POST" || app.testing {
                bail!("403:请在本机执行此操作");
            }
            crate::platform::firewall(s.config.port)?;
            return ok(json!({"ok":true}));
        }
        "locations" | "notes" => {
            let old = s.instance.clone();
            if m == "PUT" {
                relocate(app, s, b)?;
            }
            return ok(
                json!({"databaseDir":s.config.database_dir,"thumbnailDir":s.config.thumbnail_dir,"cacheDir":s.config.cache_dir,"notesDir":s.config.notes_dir,"instanceId":old,"restarting":old!=s.instance}),
            );
        }
        "photo-locations" => {
            if m == "PUT" {
                let ids = b["rootIds"].as_array().context("缺少照片目录")?;
                for id in ids {
                    store::permission(s, u, id.as_i64().context("目录编号无效")?, false, false)?;
                }
                store::set_setting(s, "photoLocations", &b["rootIds"])?;
                app.index.notify_one();
            }
            return ok(
                json!({"rootIds":store::setting(s,"photoLocations",json!([])),"roots":store::roots(s,u)?}),
            );
        }
        "photo-exclusions" => {
            if m == "PUT" {
                let entries = b["folders"].as_array().context("缺少排除文件夹列表")?;
                if entries.len() > 100 {
                    bail!("最多设置 100 个文件夹名称");
                }
                let mut names = Vec::new();
                for entry in entries {
                    let name = entry.as_str().context("文件夹名称无效")?.trim();
                    paths::name(name)?;
                    if name.chars().count() > 255 {
                        bail!("文件夹名称过长");
                    }
                    if !names
                        .iter()
                        .any(|v: &String| v.to_lowercase() == name.to_lowercase())
                    {
                        names.push(name.to_owned());
                    }
                }
                let selected = if let Some(entries) = b.get("paths") {
                    let entries = entries.as_array().context("排除路径无效")?;
                    if entries.len() > 100 {
                        bail!("最多设置 100 个排除路径");
                    }
                    let mut selected = Vec::new();
                    for entry in entries {
                        let path = std::path::Path::new(entry.as_str().context("排除路径无效")?);
                        if !path.is_absolute() || !path.is_dir() {
                            bail!("排除路径必须是存在的文件夹");
                        }
                        let canonical = std::fs::canonicalize(path)?.to_string_lossy().into_owned();
                        if !selected
                            .iter()
                            .any(|v: &String| v.eq_ignore_ascii_case(&canonical))
                        {
                            selected.push(canonical);
                        }
                    }
                    Some(selected)
                } else {
                    None
                };
                store::set_setting(s, "photoExcludedFolders", &json!(names))?;
                if let Some(selected) = selected {
                    store::set_setting(s, "photoExcludedPaths", &json!(selected))?;
                }
                app.index.notify_one();
            }
            return ok(
                json!({"folders":store::setting(s,"photoExcludedFolders",json!(["thumbnail"])),"paths":store::setting(s,"photoExcludedPaths",json!([]))}),
            );
        }
        "webdav" => {
            if !matches!(m, "GET" | "PUT") {
                bail!("405:WebDAV 设置的请求方法无效");
            }
            if m == "PUT" {
                let enabled = b["enabled"].as_bool().context("enabled 必须为布尔值")?;
                let read = b["readOnly"].as_bool().context("readOnly 必须为布尔值")?;
                let port = num(b, "port", 0);
                if !(1..=65535).contains(&port) {
                    bail!("端口须为 1–65535");
                }
                if enabled
                    && port as u16 != s.config.port
                    && (!s.config.dav_enabled || s.config.dav_port != port as u16)
                {
                    let _probe = std::net::TcpListener::bind((
                        if s.config.lan { "0.0.0.0" } else { "127.0.0.1" },
                        port as u16,
                    ))
                    .context("WebDAV 端口已占用")?;
                }
                s.config.dav_enabled = enabled;
                s.config.dav_read_only = read;
                s.config.dav_port = port as u16;
                app.save(&s.config)?;
                app.rebind.notify_one();
            }
            return ok(
                json!({"enabled":s.config.dav_enabled,"readOnly":s.config.dav_read_only,"port":s.config.dav_port,"sharedPort":s.config.port,"lanOnly":true,"lanEnabled":s.config.lan,"lanAddress":if s.config.lan { crate::platform::local_ip().ok().filter(|ip| ip.parse().is_ok_and(crate::security::private_ip)).map(|ip|format!("http://{ip}:{}/webdav/",s.config.dav_port)) } else {None}}),
            );
        }
        "photo-ai" => {
            if p.get(1) == Some(&"clear-faces") && m == "POST" {
                let tx = s.db.transaction()?;
                tx.execute("DELETE FROM photo_faces", [])?;
                tx.execute("DELETE FROM ai_people", [])?;
                tx.execute("DELETE FROM photo_ai_runs", [])?;
                tx.commit()?;
                return ok(json!({"ok":true}));
            }
            let mut config = crate::photos::ai_config(s);
            if m == "PUT" {
                if let Some(quality) = b["quality"].as_str() {
                    if !matches!(quality, "accurate" | "fast") {
                        bail!("识别精度须为 accurate 或 fast");
                    }
                    config["quality"] = json!(quality);
                }
                for k in ["enabled", "paused", "face", "ocr", "labels"] {
                    if let Some(v) = b[k].as_bool() {
                        config[k] = json!(v);
                    }
                }
                store::set_setting(s, "photoAI", &config)?;
                app.index.notify_one();
            }
            return ok(config);
        }
        "components" => {
            if m == "POST" {
                crate::components::install(app.clone(), strv(b, "component"))?;
            }
            return ok(crate::components::status(app, s));
        }
        "frpc" => return crate::components::frpc(app, s, m, p, b, local),
        _ => bail!("404:设置项不存在"),
    }
}
pub fn relocate(app: &App, s: &mut Store, b: &Value) -> Result<()> {
    let mut config = s.config.clone();
    let mut changed = false;
    let old = [
        s.config.database_dir.clone(),
        s.config.thumbnail_dir.clone(),
        s.config.cache_dir.clone(),
        s.config.notes_dir.clone(),
    ];
    for (k, d) in [
        ("databaseDir", &mut config.database_dir),
        ("thumbnailDir", &mut config.thumbnail_dir),
        ("cacheDir", &mut config.cache_dir),
        ("notesDir", &mut config.notes_dir),
    ] {
        if let Some(v) = b[k].as_str() {
            let p = PathBuf::from(v);
            if !p.is_absolute()
                || p.components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                bail!("数据路径必须为不含 .. 的绝对路径");
            }
            if paths::norm(&p) != paths::norm(d) {
                for parent in p.ancestors() {
                    if parent.exists() && paths::reparse(parent)? {
                        bail!("数据路径不能包含链接");
                    }
                }
                if p.exists() && fs::read_dir(&p)?.next().is_some() {
                    bail!("目标目录必须为空，旧版数据不会被读取或覆盖");
                }
                *d = p;
                changed = true;
            }
        }
    }
    if !changed {
        return Ok(());
    }
    let targets = [
        &config.database_dir,
        &config.thumbnail_dir,
        &config.cache_dir,
        &config.notes_dir,
    ];
    for (i, p) in targets.iter().enumerate() {
        for (j, other) in targets.iter().enumerate().skip(i + 1) {
            if paths::norm(p) == paths::norm(other)
                || (paths::within(p, other))
                || (i != 0 && paths::within(other, p))
            {
                bail!("数据子目录不可重叠，仅允许数据库目录包含独立子目录");
            }
            let _ = j;
        }
        if paths::norm(p) != paths::norm(&old[i]) {
            for previous in &old {
                if paths::within(p, previous) || paths::within(previous, p) {
                    bail!("迁移目标不能与原数据目录重叠");
                }
            }
        }
    }
    for p in targets {
        fs::create_dir_all(p)?;
    }
    // SQLite backup takes a consistent snapshot including WAL. Originals are retained.
    let db_changed = paths::norm(&config.database_dir) != paths::norm(&s.config.database_dir);
    let notes_changed = paths::norm(&config.notes_dir) != paths::norm(&s.config.notes_dir);
    if db_changed {
        s.db.backup(
            "main",
            config.database_dir.join("homenas-rust.sqlite"),
            None::<fn(rusqlite::backup::Progress)>,
        )?;
    }
    if notes_changed {
        s.notes.backup(
            "main",
            config.notes_dir.join("homenas-rust-notes.sqlite"),
            None::<fn(rusqlite::backup::Progress)>,
        )?;
        let key = config.notes_dir.join(".homenas-notes-key");
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&key)?;
        crate::platform::secure_file(&key)?;
        use std::io::Write;
        f.write_all(&s.key)?;
        f.sync_all()?;
    }
    if paths::norm(&config.thumbnail_dir) != paths::norm(&s.config.thumbnail_dir) {
        for e in fs::read_dir(&s.config.thumbnail_dir)? {
            let e = e?;
            if e.path().is_file() && !paths::reparse(&e.path())? {
                fs::copy(e.path(), config.thumbnail_dir.join(e.file_name()))?;
            }
        }
    }
    let new_db = if db_changed {
        Some(store::open_db(
            &config.database_dir.join("homenas-rust.sqlite"),
        )?)
    } else {
        None
    };
    let new_notes = if notes_changed {
        Some(store::open_db(
            &config.notes_dir.join("homenas-rust-notes.sqlite"),
        )?)
    } else {
        None
    };
    for db in [&new_db, &new_notes].into_iter().flatten() {
        let result: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if result != "ok" {
            bail!("迁移数据库校验失败");
        }
    }
    let mut history = store::setting(s, "protectedHistory", json!([]));
    for d in [
        &s.config.database_dir,
        &s.config.cache_dir,
        &s.config.thumbnail_dir,
        &s.config.notes_dir,
    ] {
        history.as_array_mut().unwrap().push(json!(d));
    }
    if let Some(ref db) = new_db {
        db.execute("INSERT INTO settings(key,value) VALUES('protectedHistory',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[history.to_string()])?;
    } else {
        store::set_setting(s, "protectedHistory", &history)?;
    }
    app.save(&config)?;
    if let Some(db) = new_db {
        s.db = db;
    }
    if let Some(db) = new_notes {
        s.notes = db;
    }
    s.config = config;
    s.instance = uuid::Uuid::new_v4().to_string();
    app.index.notify_one();
    Ok(())
}
