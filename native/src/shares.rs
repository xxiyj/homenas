//! Optional extraction codes, bounded access and folder archives.
use crate::{
    api::{ContextData, Reply, num, strv},
    archive::Archive,
    paths,
    store::{self, Store},
};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
pub fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS share_policy(token_hash TEXT PRIMARY KEY REFERENCES shares(token_hash) ON DELETE CASCADE,code_hash TEXT NOT NULL,max_visits INTEGER NOT NULL DEFAULT 0,visits INTEGER NOT NULL DEFAULT 0,last_access INTEGER);
    CREATE TABLE IF NOT EXISTS share_attempts(identity TEXT PRIMARY KEY,attempts INTEGER NOT NULL,until_ms INTEGER NOT NULL);")?;
    Ok(())
}
pub fn configure(s: &Store, token: &str, b: &Value) -> Result<()> {
    let code = strv(b, "code");
    if !code.is_empty() && (!(6..=64).contains(&code.len()) || code.chars().any(char::is_control)) {
        bail!("提取码须为 6 至 64 字节");
    }
    let limit = num(b, "maxVisits", 0);
    if !(0..=100000).contains(&limit) {
        bail!("访问次数须为 0 至 100000，0 表示不限");
    }
    let hash = store::hash(token);
    let code_hash = if code.is_empty() {
        String::new()
    } else {
        store::hash(format!("{hash}:{code}"))
    };
    s.db.execute(
        "INSERT INTO share_policy(token_hash,code_hash,max_visits) VALUES(?1,?2,?3)",
        params![hash, code_hash, limit],
    )?;
    Ok(())
}
pub fn policy(s: &Store, hash: &str) -> Value {
    s.db.query_row("SELECT code_hash!='',max_visits,visits,last_access FROM share_policy WHERE token_hash=?1",[hash],|r|Ok(json!({"protected":r.get::<_,bool>(0)?,"maxVisits":r.get::<_,i64>(1)?,"visits":r.get::<_,i64>(2)?,"lastAccess":r.get::<_,Option<i64>>(3)?}))).unwrap_or(json!({"protected":false,"maxVisits":0,"visits":0}))
}
pub fn access(s: &Store, c: &ContextData, token: &str) -> Result<Reply> {
    let hash = store::hash(token);
    let now = crate::activity::now();
    let (id, rel, creator, expires): (i64, String, i64, i64) =
        s.db.query_row(
            "SELECT root_id,relative_path,created_by,expires_at FROM shares WHERE token_hash=?1",
            [&hash],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .context("404:分享不存在或已失效")?;
    if expires < now {
        bail!("404:分享已过期");
    }
    let user = store::user_by_id(s, creator)?;
    let root = store::permission(s, &user, id, false, false)?;
    let target = paths::resolve(s, &root, &rel, false)?;
    let (code, limit, visits): (String, i64, i64) =
        s.db.query_row(
            "SELECT code_hash,max_visits,visits FROM share_policy WHERE token_hash=?1",
            [&hash],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap_or_default();
    if limit > 0 && visits >= limit {
        bail!("404:分享访问次数已用完");
    }
    if !matches!(c.method.as_str(), "GET" | "HEAD") && (c.method != "POST" || code.is_empty()) {
        bail!("405:分享仅允许读取");
    }
    if !code.is_empty() {
        if c.method != "POST" {
            return Ok(Reply::ShareForm(false));
        }
        let identity = store::hash(format!("share:{}", c.source));
        let (attempts, until): (i64, i64) =
            s.db.query_row(
                "SELECT attempts,until_ms FROM share_attempts WHERE identity=?1",
                [&identity],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or_default();
        if attempts >= 5 && until > now {
            bail!("429:提取码尝试过多，请 15 分钟后再试");
        }
        if code != store::hash(format!("{hash}:{}", strv(&c.body, "code"))) {
            s.db.execute("DELETE FROM share_attempts WHERE until_ms<?1", [now])?;
            s.db.execute("INSERT INTO share_attempts VALUES(?1,1,?2) ON CONFLICT(identity) DO UPDATE SET attempts=attempts+1",params![identity,now+900000])?;
            return Ok(Reply::ShareForm(true));
        }
        s.db.execute("DELETE FROM share_attempts WHERE identity=?1", [identity])?;
    }
    let reply = if target.is_dir() {
        Reply::Archive(Archive::prepare(s, &user, id, &json!({"path":rel}))?)
    } else if target.is_file() {
        Reply::File(target, true)
    } else {
        bail!("404:文件不存在");
    };
    if c.method != "HEAD" {
        s.db.execute(
            "UPDATE share_policy SET visits=visits+1,last_access=?1 WHERE token_hash=?2",
            params![now, hash],
        )?;
    }
    Ok(reply)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_visit_limit_and_revocation_are_enforced() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        let s = f.app.store.lock().unwrap();
        let token = "test-share";
        let hash = store::hash(token);
        s.db.execute("INSERT INTO shares(token_hash,root_id,relative_path,expires_at,created_by) VALUES(?1,1,'readme.txt',?2,1)",params![hash,crate::activity::now()+100000])?;
        configure(&s, token, &json!({"code":"123456","maxVisits":1}))?;
        let mut c = ContextData {
            method: "GET".into(),
            path: "".into(),
            query: json!({}),
            body: json!({}),
            cookie: "".into(),
            local: false,
            origin: "".into(),
            source: "fixture".into(),
        };
        assert!(matches!(access(&s, &c, token)?, Reply::ShareForm(false)));
        c.method = "POST".into();
        c.body = json!({"code":"bad"});
        assert!(matches!(access(&s, &c, token)?, Reply::ShareForm(true)));
        assert_eq!(policy(&s, &hash)["visits"], 0);
        c.body = json!({"code":"123456"});
        assert!(matches!(access(&s, &c, token)?, Reply::File(_, true)));
        assert_eq!(policy(&s, &hash)["visits"], 1);
        assert!(access(&s, &c, token).is_err());
        s.db.execute("DELETE FROM shares", [])?;
        assert!(access(&s, &c, token).is_err());
        Ok(())
    }
}
