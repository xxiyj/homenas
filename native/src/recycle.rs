//! Same-volume, recoverable deletes. Payloads are never purged automatically.
use crate::{
    api::{Reply, num, ok, strv},
    paths,
    store::{self, Store, User},
};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn area(root: &Path) -> Result<PathBuf> {
    let p = root.join(".homenas-recycle");
    if !p.exists() {
        fs::create_dir(&p)?;
    }
    if paths::reparse(&p)? || !p.is_dir() {
        bail!("403:回收站位置不安全");
    }
    Ok(p)
}
fn entry(root: &Path, id: &str) -> Result<PathBuf> {
    if uuid::Uuid::parse_str(id).is_err() {
        bail!("400:回收记录无效");
    }
    let p = area(root)?.join(id);
    if !p.is_dir() || paths::reparse(&p)? {
        bail!("404:回收记录不存在");
    }
    Ok(p)
}
pub fn put(s: &Store, u: &User, id: i64, rel: &str) -> Result<Value> {
    if rel.is_empty() {
        bail!("403:不能删除共享根目录");
    }
    let root = store::permission(s, u, id, false, true)?;
    let source = paths::resolve(s, &root, rel, true)?;
    let token = uuid::Uuid::new_v4().to_string();
    let dir = area(&root)?.join(&token);
    fs::create_dir(&dir)?;
    let record = json!({"id":token,"rootId":id,"rootPath":root,"path":rel,"deletedBy":u.uuid,"deletedAt":chrono::Utc::now().timestamp_millis()});
    store::atomic_write(&dir.join("record.json"), &serde_json::to_vec(&record)?)?;
    // Manifest precedes the atomic move: interrupted records without payloads
    // are ignored, while any moved payload always retains its original path.
    fs::rename(source, dir.join("payload"))?;
    Ok(record)
}
pub fn api(s: &Store, u: &User, method: &str, p: &[&str], body: &Value) -> Result<Reply> {
    if method == "GET" && p == ["recycle"] {
        let mut items = vec![];
        for r in store::roots(s, u)? {
            let id = num(&r, "id", 0);
            let root = store::permission(s, u, id, false, false)?;
            let area = root.join(".homenas-recycle");
            if !area.is_dir() || paths::reparse(&area)? {
                continue;
            }
            for e in fs::read_dir(area)? {
                let e = e?;
                let id_str = e.file_name().to_string_lossy().into_owned();
                let Ok(dir) = entry(&root, &id_str) else {
                    continue;
                };
                let manifest = dir.join("record.json");
                if !dir.join("payload").exists()
                    || paths::reparse(&manifest).unwrap_or(true)
                    || fs::metadata(&manifest).map_or(true, |m| m.len() > 32768)
                {
                    continue;
                }
                let Ok(mut v) = serde_json::from_slice::<Value>(&fs::read(manifest)?) else {
                    continue;
                };
                if v["rootPath"] != json!(root)
                    || v["rootId"] != id
                    || v["id"] != id_str
                    || u.role != "owner" && v["deletedBy"] != u.uuid
                {
                    continue;
                }
                v.as_object_mut().unwrap().remove("rootPath");
                items.push(v);
            }
        }
        items.sort_by_key(|v| std::cmp::Reverse(num(v, "deletedAt", 0)));
        return ok(json!({"items":items}));
    }
    if method == "POST" && p.len() == 3 && p[2] == "restore" {
        let id = num(body, "rootId", 0);
        let root = store::permission(s, u, id, true, false)?;
        let dir = entry(&root, p[1])?;
        let manifest = dir.join("record.json");
        if paths::reparse(&manifest).unwrap_or(true)
            || fs::metadata(&manifest).map_or(true, |m| m.len() > 32768)
        {
            bail!("403:回收记录无效");
        }
        let v: Value = serde_json::from_slice(&fs::read(manifest)?)?;
        if v["rootPath"] != json!(root)
            || v["rootId"] != id
            || v["id"] != p[1]
            || u.role != "owner" && v["deletedBy"] != u.uuid
        {
            bail!("403:无权恢复此记录");
        }
        let rel = strv(&v, "path");
        if rel.is_empty() {
            bail!("403:恢复路径无效");
        }
        let dest = paths::resolve(s, &root, rel, false)?;
        if dest.exists() {
            bail!("409:原路径已有文件，请先重命名后重试");
        }
        if !dest.parent().is_some_and(Path::is_dir) {
            bail!("409:原父目录已不存在，请先创建目录");
        }
        let payload = dir.join("payload");
        if paths::reparse(&payload)? {
            bail!("403:不能恢复链接");
        }
        fs::rename(payload, dest)?;
        let _ = fs::remove_file(dir.join("record.json"));
        let _ = fs::remove_dir(dir);
        return ok(json!({"ok":true}));
    }
    bail!("404:回收站接口不存在")
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Fixture;
    #[test]
    fn restore_preserves_bytes_and_refuses_overwrite_or_wrong_account() -> Result<()> {
        let f = Fixture::new()?;
        f.grant(true, true)?;
        let s = f.app.store.lock().unwrap();
        let v = put(&s, &f.member, 1, "readme.txt")?;
        assert!(!f.root.join("readme.txt").exists());
        let id = strv(&v, "id");
        let p = ["recycle", id, "restore"];
        fs::write(f.root.join("readme.txt"), b"new")?;
        assert!(api(&s, &f.member, "POST", &p, &json!({"rootId":1})).is_err());
        assert_eq!(fs::read(f.root.join("readme.txt"))?, b"new");
        fs::remove_file(f.root.join("readme.txt"))?;
        api(&s, &f.owner, "POST", &p, &json!({"rootId":1}))?;
        assert_eq!(fs::read(f.root.join("readme.txt"))?, b"original");
        Ok(())
    }
    #[test]
    fn delete_permission_does_not_grant_restore_write() -> Result<()> {
        let f = Fixture::new()?;
        f.grant(false, true)?;
        let s = f.app.store.lock().unwrap();
        let v = put(&s, &f.member, 1, "readme.txt")?;
        assert!(
            api(
                &s,
                &f.member,
                "POST",
                &["recycle", strv(&v, "id"), "restore"],
                &json!({"rootId":1})
            )
            .is_err()
        );
        assert!(paths::resolve(&s, &f.root, ".homenas-recycle", false).is_err());
        Ok(())
    }
}
