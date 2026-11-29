//! Persistent chunk uploads; each request rechecks the account and destination grant.
use crate::{
    api::{self, Reply, ok},
    paths,
    store::{self, App, Store, User},
};
use anyhow::{Context, Result, bail};
use fs2::FileExt;
use rusqlite::params;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
};
const CHUNK: usize = 2 * 1024 * 1024;
const TTL: i64 = 7 * 24 * 3600 * 1000;

pub fn initialize(s: &rusqlite::Connection) -> Result<()> {
    s.execute_batch("CREATE TABLE IF NOT EXISTS upload_sessions(id TEXT PRIMARY KEY,user_uuid TEXT NOT NULL,root_id INTEGER NOT NULL,path TEXT NOT NULL,size INTEGER NOT NULL,modified INTEGER NOT NULL,updated_at INTEGER NOT NULL);")?;
    s.execute_batch("CREATE TABLE IF NOT EXISTS upload_commits(id TEXT PRIMARY KEY,user_uuid TEXT NOT NULL,name TEXT NOT NULL,created_at INTEGER NOT NULL);")?;
    Ok(())
}
fn area(s: &Store) -> PathBuf {
    s.config.database_dir.join(".homenas-uploads")
}
fn blob(s: &Store, id: &str) -> Result<PathBuf> {
    uuid::Uuid::parse_str(id).context("上传编号无效")?;
    Ok(area(s).join(id))
}
fn session(s: &Store, u: &User, id: &str) -> Result<Value> {
    let row:(i64,String,i64,i64,i64) = s.db.query_row("SELECT root_id,path,size,modified,updated_at FROM upload_sessions WHERE id=?1 AND user_uuid=?2",params![id,u.uuid],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).context("404:上传任务不存在或已过期")?;
    if crate::activity::now() - row.4 > TTL {
        bail!("404:上传任务已过期，请重新上传");
    }
    let root = store::permission(s, u, row.0, true, false)?;
    paths::resolve(s, &root, &row.1, true)?;
    let offset = fs::metadata(blob(s, id)?)?.len();
    Ok(
        json!({"id":id,"rootId":row.0,"path":row.1,"size":row.2,"modified":row.3,"offset":offset,"chunkSize":CHUNK}),
    )
}
pub fn api(_app: &App, s: &Store, u: &User, m: &str, p: &[&str], b: &Value) -> Result<Reply> {
    if p.len() == 2 && m == "GET" {
        let ids=s.db.prepare("SELECT id FROM upload_sessions WHERE user_uuid=?1 ORDER BY updated_at DESC LIMIT 200")?.query_map([&u.uuid],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let items: Vec<_> = ids.iter().filter_map(|id| session(s, u, id).ok()).collect();
        return ok(json!({"items":items}));
    }
    if p.len() == 2 && m == "POST" {
        let root_id = api::num(b, "rootId", 0);
        let root = store::permission(s, u, root_id, true, false)?;
        let path = api::strv(b, "path");
        if path.is_empty() {
            bail!("上传文件路径不能为空");
        }
        let dest = paths::resolve(s, &root, path, true)?;
        if dest.is_dir() {
            bail!("409:上传目标是文件夹");
        }
        let size = api::num(b, "size", -1);
        if !(0..=1024_i64.pow(4)).contains(&size) {
            bail!("上传大小不合法或超过 1 TB");
        }
        cleanup(s)?;
        let count: i64 = s.db.query_row(
            "SELECT count(*) FROM upload_sessions WHERE user_uuid=?1",
            [&u.uuid],
            |r| r.get(0),
        )?;
        if count >= 200 {
            bail!("429:未完成任务过多，请先清理任务");
        }
        fs::create_dir_all(area(s))?;
        crate::platform::secure_file(&area(s))?;
        let id = uuid::Uuid::new_v4().to_string();
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(blob(s, &id)?)?;
        crate::platform::secure_file(&blob(s, &id)?)?;
        s.db.execute(
            "INSERT INTO upload_sessions VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                id,
                u.uuid,
                root_id,
                path,
                size,
                api::num(b, "modified", 0),
                crate::activity::now()
            ],
        )?;
        return ok(session(s, u, &id)?);
    }
    if p.len() == 3 && m == "GET" {
        return ok(session(s, u, p[2])?);
    }
    if p.len() == 3 && m == "DELETE" {
        session(s, u, p[2])?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(blob(s, p[2])?)?;
        lock.try_lock_exclusive()
            .context("409:上传任务正在保存，请稍后重试")?;
        drop(lock);
        fs::remove_file(blob(s, p[2])?)?;
        s.db.execute("DELETE FROM upload_sessions WHERE id=?1", [p[2]])?;
        return ok(json!({"ok":true}));
    }
    if p.len() == 4 && p[3] == "commit" && m == "POST" {
        if let Ok(name) = s.db.query_row(
            "SELECT name FROM upload_commits WHERE id=?1 AND user_uuid=?2",
            params![p[2], u.uuid],
            |r| r.get::<_, String>(0),
        ) {
            return ok(json!({"ok":true,"name":name}));
        }
        let meta = session(s, u, p[2])?;
        if meta["offset"] != meta["size"] {
            bail!("409:文件尚未上传完整");
        }
        return Ok(Reply::UploadCommit(UploadCommit {
            user: u.clone(),
            id: p[2].into(),
        }));
    }
    bail!("404:上传操作不存在")
}
pub fn chunk(
    s: &Store,
    u: &User,
    id: &str,
    offset: u64,
    verify: bool,
    bytes: &[u8],
) -> Result<Value> {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(blob(s, id)?)?;
    file.try_lock_exclusive()
        .context("409:上传任务正在保存，请稍后重试")?;
    let meta = session(s, u, id)?;
    let length = meta["offset"].as_u64().unwrap();
    let total = meta["size"].as_u64().unwrap();
    if bytes.is_empty() || bytes.len() > CHUNK {
        bail!("413:上传数据块大小不合法");
    }
    if verify {
        if offset
            .checked_add(bytes.len() as u64)
            .is_none_or(|v| v > length)
        {
            bail!("409:校验范围无效");
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut existing = vec![0; bytes.len()];
        file.read_exact(&mut existing)?;
        if existing != bytes {
            bail!("409:所选文件与原任务不一致，请取消后重新上传");
        }
    } else {
        if offset != length
            || offset
                .checked_add(bytes.len() as u64)
                .is_none_or(|n| n > total)
        {
            bail!("409:上传偏移不一致，请刷新任务进度后重试");
        }
        file.seek(SeekFrom::Start(length))?;
        file.write_all(bytes)?;
        file.sync_data()?;
    }
    s.db.execute(
        "UPDATE upload_sessions SET updated_at=?1 WHERE id=?2",
        params![crate::activity::now(), id],
    )?;
    Ok(json!({"offset":if verify {length}else{length+bytes.len() as u64}}))
}
pub fn cleanup(s: &Store) -> Result<()> {
    s.db.execute(
        "DELETE FROM upload_commits WHERE created_at<?1",
        [crate::activity::now() - TTL],
    )?;
    let ids =
        s.db.prepare("SELECT id FROM upload_sessions WHERE updated_at<?1")?
            .query_map([crate::activity::now() - TTL], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        if let Ok(lock) = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(blob(s, &id)?)
        {
            if lock.try_lock_exclusive().is_err() {
                continue;
            }
        }
        let _ = fs::remove_file(blob(s, &id)?);
        s.db.execute("DELETE FROM upload_sessions WHERE id=?1", [id])?;
    }
    Ok(())
}

pub struct UploadCommit {
    user: User,
    id: String,
}
struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
impl UploadCommit {
    pub fn run(self, app: &App) -> Result<Reply> {
        let (mut input, original, instance, meta) = {
            let s = app.store.lock().unwrap();
            let meta = session(&s, &self.user, &self.id)?;
            let input = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(blob(&s, &self.id)?)?;
            input
                .try_lock_exclusive()
                .context("409:上传任务正在保存，请稍后重试")?;
            if input.metadata()?.len() != meta["size"].as_u64().unwrap() {
                bail!("409:上传未完成");
            }
            let root =
                store::permission(&s, &self.user, api::num(&meta, "rootId", 0), true, false)?;
            let original = paths::resolve(&s, &root, api::strv(&meta, "path"), true)?;
            fs::create_dir_all(original.parent().context("上传目录无效")?)?;
            (input, original, s.instance.clone(), meta)
        };
        let temp = Temporary(original.with_file_name(format!(".homenas-upload-{}", self.id)));
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp.0)?;
        let mut buffer = vec![0; CHUNK];
        loop {
            if app.shutdown.is_cancelled() {
                bail!("503:服务正在退出，上传进度已保留");
            }
            let n = input.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            output.write_all(&buffer[..n])?;
        }
        output.sync_all()?;
        drop(output);
        let s = app.store.lock().unwrap();
        session(&s, &self.user, &self.id)?;
        let root = store::permission(&s, &self.user, api::num(&meta, "rootId", 0), true, false)?;
        if s.instance != instance
            || paths::resolve(&s, &root, api::strv(&meta, "path"), true)? != original
        {
            bail!("409:目标目录已变化");
        }
        let mut dest = original.clone();
        if dest.exists() {
            let stem = original
                .file_stem()
                .context("文件名无效")?
                .to_string_lossy();
            let ext = original
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            for n in 2..=10000 {
                dest = original.with_file_name(format!("{stem} ({n}){ext}"));
                if !dest.exists() {
                    break;
                }
            }
        }
        if paths::protected(&s, &dest, true) {
            bail!("403:目标目录受保护");
        }
        paths::commit(&s, &temp.0, &dest, false)?;
        let name = dest.file_name().unwrap().to_string_lossy().to_string();
        s.db.execute(
            "INSERT INTO upload_commits VALUES(?1,?2,?3,?4)",
            params![self.id, self.user.uuid, name, crate::activity::now()],
        )?;
        s.db.execute("DELETE FROM upload_sessions WHERE id=?1", [&self.id])?;
        drop(input);
        let _ = fs::remove_file(blob(&s, &self.id)?);
        app.index.notify_one();
        ok(json!({"ok":true,"name":name}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunks_survive_reopen_recheck_permissions_and_preserve_existing_files() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        f.grant(true, false)?;
        let id = {
            let s = f.app.store.lock().unwrap();
            let Reply::Json(_, meta, _) = api(
                &f.app,
                &s,
                &f.member,
                "POST",
                &["api", "uploads"],
                &json!({"rootId":1,"path":"dir/readme.txt","size":6}),
            )?
            else {
                unreachable!()
            };
            let id = meta["id"].as_str().unwrap().to_string();
            chunk(&s, &f.member, &id, 0, false, b"abc")?;
            assert!(chunk(&s, &f.member, &id, 0, false, b"abc").is_err());
            assert!(chunk(&s, &f.owner, &id, 3, false, b"def").is_err());
            id
        };
        f.grant(false, false)?;
        {
            let s = f.app.store.lock().unwrap();
            assert!(chunk(&s, &f.member, &id, 3, false, b"def").is_err());
        }
        f.grant(true, false)?;
        let s = f.app.store.lock().unwrap();
        assert_eq!(session(&s, &f.member, &id)?["offset"], 3);
        assert!(chunk(&s, &f.member, &id, 0, true, b"xxx").is_err());
        chunk(&s, &f.member, &id, 0, true, b"abc")?;
        chunk(&s, &f.member, &id, 3, false, b"def")?;
        fs::create_dir_all(f.root.join("dir"))?;
        fs::write(f.root.join("dir/readme.txt"), b"keep")?;
        let reply = api(
            &f.app,
            &s,
            &f.member,
            "POST",
            &["api", "uploads", &id, "commit"],
            &json!({}),
        )?;
        drop(s);
        let Reply::UploadCommit(job) = reply else {
            unreachable!()
        };
        job.run(&f.app)?;
        let s = f.app.store.lock().unwrap();
        assert!(matches!(
            api(
                &f.app,
                &s,
                &f.member,
                "POST",
                &["api", "uploads", &id, "commit"],
                &json!({})
            )?,
            Reply::Json(..)
        ));
        assert_eq!(fs::read(f.root.join("dir/readme.txt"))?, b"keep");
        assert_eq!(fs::read(f.root.join("dir/readme (2).txt"))?, b"abcdef");
        assert!(
            api(
                &f.app,
                &s,
                &f.owner,
                "POST",
                &["api", "uploads"],
                &json!({"rootId":1,"path":"../escape","size":1})
            )
            .is_err()
        );
        Ok(())
    }
}
