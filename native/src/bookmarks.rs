//! Account-private directory shortcuts; authorization is checked on every read.
use crate::{
    api::{Reply, num, ok, strv},
    paths,
    store::{self, Store, User},
};
use anyhow::{Result, bail};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
pub fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS folder_bookmarks(id TEXT PRIMARY KEY,user_uuid TEXT NOT NULL,root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,path TEXT NOT NULL,UNIQUE(user_uuid,root_id,path));")?;
    Ok(())
}
pub fn api(s: &Store, u: &User, method: &str, p: &[&str], b: &Value) -> Result<Reply> {
    if method == "GET" && p.len() == 2 {
        let rows = s.db.prepare("SELECT b.id,b.root_id,b.path,r.name FROM folder_bookmarks b JOIN roots r ON r.id=b.root_id WHERE b.user_uuid=?1 ORDER BY b.rowid DESC LIMIT 30")?.query_map([&u.uuid], |r| Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let items: Vec<Value> = rows
            .into_iter()
            .filter_map(|(id, root, path, name)| {
                let directory = store::permission(s, u, root, false, false).ok()?;
                let target = paths::resolve(s, &directory, &path, false).ok()?;
                target
                    .is_dir()
                    .then(|| json!({"id":id,"rootId":root,"path":path,"rootName":name}))
            })
            .collect();
        return ok(json!({"items":items}));
    }
    if method == "POST" && p.len() == 2 {
        let root = num(b, "rootId", 0);
        let path = strv(b, "path");
        let directory = store::permission(s, u, root, false, false)?;
        if !paths::resolve(s, &directory, path, false)?.is_dir() {
            bail!("只能收藏文件夹");
        }
        let count: i64 = s.db.query_row(
            "SELECT count(*) FROM folder_bookmarks WHERE user_uuid=?1",
            [&u.uuid],
            |r| r.get(0),
        )?;
        if count >= 30 {
            bail!("最多收藏 30 个文件夹，请先移除不需要的收藏");
        }
        s.db.execute(
            "INSERT OR IGNORE INTO folder_bookmarks VALUES(?1,?2,?3,?4)",
            params![uuid::Uuid::new_v4().to_string(), u.uuid, root, path],
        )?;
        return ok(json!({"ok":true}));
    }
    if method == "DELETE" && p.len() == 3 {
        s.db.execute(
            "DELETE FROM folder_bookmarks WHERE id=?1 AND user_uuid=?2",
            params![p[2], u.uuid],
        )?;
        return ok(json!({"ok":true}));
    }
    bail!("404:收藏操作不存在")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_are_private_and_disappear_when_access_is_revoked() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        f.grant(false, false)?;
        let s = f.app.store.lock().unwrap();
        api(
            &s,
            &f.member,
            "POST",
            &["api", "bookmarks"],
            &json!({"rootId":1,"path":""}),
        )?;
        let Reply::Json(_, v, _) = api(&s, &f.owner, "GET", &["api", "bookmarks"], &json!({}))?
        else {
            unreachable!()
        };
        assert!(v["items"].as_array().unwrap().is_empty());
        s.db.execute("DELETE FROM root_permissions", [])?;
        let Reply::Json(_, v, _) = api(&s, &f.member, "GET", &["api", "bookmarks"], &json!({}))?
        else {
            unreachable!()
        };
        assert!(v["items"].as_array().unwrap().is_empty());
        Ok(())
    }
}
