//! Persistent owner notifications and background work history.
use crate::{
    api::{Reply, ok},
    store::{self, App, Store, User},
};
use anyhow::{Result, bail};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::sync::Arc;

const SYNC_STATE_ID: &str = "backup-sync-state";

pub fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS work_history(id TEXT PRIMARY KEY,kind TEXT NOT NULL,status TEXT NOT NULL,detail TEXT NOT NULL,created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS notifications(id TEXT PRIMARY KEY,title TEXT NOT NULL,detail TEXT NOT NULL,target TEXT NOT NULL,active INTEGER NOT NULL DEFAULT 1,unread INTEGER NOT NULL DEFAULT 1,updated_at INTEGER NOT NULL);")?;
    db.execute("UPDATE work_history SET status='interrupted',updated_at=?1 WHERE status IN ('queued','running')", [now()])?;
    db.execute(
        "DELETE FROM work_history WHERE kind IN ('backup','cloud_backup') AND id!=?1",
        [SYNC_STATE_ID],
    )?;
    Ok(())
}
pub fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
pub fn notice(
    s: &Store,
    id: &str,
    title: &str,
    detail: &str,
    target: &str,
    active: bool,
) -> Result<()> {
    s.db.execute("INSERT INTO notifications(id,title,detail,target,active,unread,updated_at) VALUES(?1,?2,?3,?4,?5,1,?6) ON CONFLICT(id) DO UPDATE SET title=excluded.title,detail=excluded.detail,target=excluded.target,active=excluded.active,unread=CASE WHEN notifications.active!=excluded.active OR notifications.detail!=excluded.detail THEN 1 ELSE notifications.unread END,updated_at=CASE WHEN notifications.active!=excluded.active OR notifications.detail!=excluded.detail THEN excluded.updated_at ELSE notifications.updated_at END", params![id,title,detail,target,active,now()])?;
    Ok(())
}
pub fn work(s: &Store, id: &str, kind: &str, status: &str, detail: Value) -> Result<()> {
    let (id, kind) = if matches!(kind, "backup" | "cloud_backup") {
        s.db.execute(
            "DELETE FROM work_history WHERE kind IN ('backup','cloud_backup') AND id!=?1",
            [SYNC_STATE_ID],
        )?;
        (SYNC_STATE_ID, "backup")
    } else {
        (id, kind)
    };
    s.db.execute("INSERT INTO work_history(id,kind,status,detail,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?5) ON CONFLICT(id) DO UPDATE SET kind=excluded.kind,status=excluded.status,detail=excluded.detail,updated_at=excluded.updated_at",params![id,kind,status,detail.to_string(),now()])?;
    Ok(())
}
pub fn api(s: &Store, u: &User, m: &str, p: &[&str], _body: &Value) -> Result<Reply> {
    let current = store::user_by_id(s, u.id)?;
    if current.uuid != u.uuid {
        bail!("403:账号身份已变化");
    }
    current.owner()?;
    if m == "GET" && p.len() == 2 {
        let notices = s.db.prepare("SELECT id,title,detail,target,active,unread,updated_at FROM notifications ORDER BY active DESC,updated_at DESC LIMIT 100")?.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"title":r.get::<_,String>(1)?,"detail":r.get::<_,String>(2)?,"target":r.get::<_,String>(3)?,"active":r.get::<_,bool>(4)?,"unread":r.get::<_,bool>(5)?,"updatedAt":r.get::<_,i64>(6)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let jobs = s.db.prepare("SELECT id,kind,status,detail,created_at,updated_at FROM work_history ORDER BY updated_at DESC LIMIT 100")?.query_map([],|r|{let detail:String=r.get(3)?;Ok(json!({"id":r.get::<_,String>(0)?,"kind":r.get::<_,String>(1)?,"status":r.get::<_,String>(2)?,"detail":serde_json::from_str::<Value>(&detail).unwrap_or(json!({})),"createdAt":r.get::<_,i64>(4)?,"updatedAt":r.get::<_,i64>(5)?}))})?.collect::<rusqlite::Result<Vec<_>>>()?;
        return ok(json!({"notifications":notices,"jobs":jobs}));
    }
    if m == "POST" && p.get(2) == Some(&"read") && p.len() == 3 {
        s.db.execute("UPDATE notifications SET unread=0", [])?;
        return ok(json!({"ok":true}));
    }
    bail!("404:通知操作不存在")
}
fn inspect(app: &App) -> Result<()> {
    let (instance, roots) = {
        let s = app.store.lock().unwrap();
        if !store::has_owner(&s) {
            return Ok(());
        }
        let roots =
            s.db.prepare("SELECT id,name,path FROM roots")?
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        std::path::PathBuf::from(r.get::<_, String>(2)?),
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        (s.instance.clone(), roots)
    };
    for (id, name, path) in roots {
        // A disconnected network drive can block filesystem probes. Never hold
        // the database writer while waiting on a drive, and discard stale probes.
        let online = path.is_dir();
        let space = if online {
            crate::platform::disk_space(&path)
        } else {
            None
        };
        if app.shutdown.is_cancelled() {
            return Ok(());
        }
        let s = app.store.lock().unwrap();
        if s.instance != instance {
            return Ok(());
        }
        let unchanged: bool = s.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM roots WHERE id=?1 AND name=?2 AND path=?3)",
            params![id, name, path.to_string_lossy()],
            |r| r.get(0),
        )?;
        if !unchanged {
            continue;
        }
        let key = format!("root-{id}");
        if !online || exists(&s, &key)? {
            notice(
                &s,
                &key,
                if online {
                    "共享目录已恢复"
                } else {
                    "共享目录离线"
                },
                &name,
                "health",
                !online,
            )?;
        }
        if let Some((total, free, _)) = space {
            let low = total > 0 && free as f64 / total as f64 <= 0.1;
            let key = format!("space-{id}");
            if low || exists(&s, &key)? {
                notice(
                    &s,
                    &key,
                    if low {
                        "磁盘可用空间不足 10%"
                    } else {
                        "磁盘空间已恢复"
                    },
                    &name,
                    "health",
                    low,
                )?;
            }
        }
    }
    let error = app.frpc_error.lock().unwrap().clone();
    let s = app.store.lock().unwrap();
    if s.instance != instance {
        return Ok(());
    }
    if error.is_some() || exists(&s, "relay")? {
        notice(
            &s,
            "relay",
            if error.is_some() {
                "外网连接异常"
            } else {
                "外网连接异常已解除"
            },
            if error.is_some() {
                "请检查外网连接设置和运行日志"
            } else {
                "当前没有报告连接错误"
            },
            "settings",
            error.is_some(),
        )?;
    }
    let plan = store::setting(&s, "backupPlan", json!({}));
    if plan["enabled"] == true {
        let minutes = plan["intervalMinutes"]
            .as_i64()
            .unwrap_or_else(|| plan["intervalHours"].as_i64().unwrap_or(24) * 60);
        let last = store::setting(&s, "backupLastSuccess", json!(0))
            .as_i64()
            .unwrap_or(0);
        let since = if last > 0 {
            last
        } else {
            plan["savedAt"].as_i64().unwrap_or(now())
        };
        let late = now() - since > (minutes * 3).max(60) * 60_000;
        if late || exists(&s, "backup-overdue")? {
            notice(
                &s,
                "backup-overdue",
                if late {
                    "备份已长时间未成功"
                } else {
                    "备份状态已恢复"
                },
                "请在设置中的备份页检查任务记录",
                "backups",
                late,
            )?;
        }
    }
    Ok(())
}
fn exists(s: &Store, id: &str) -> Result<bool> {
    Ok(s.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM notifications WHERE id=?1)",
        [id],
        |r| r.get(0),
    )?)
}
pub async fn maintenance(app: Arc<App>) {
    loop {
        let a = app.clone();
        let result = tokio::task::spawn_blocking(move || {
            inspect(&a)?;
            crate::backup::scheduled(&a)
        })
        .await;
        if let Err(e) = result.unwrap_or_else(|e| Err(e.into())) {
            tracing::warn!("维护检查失败: {e:#}");
        }
        tokio::select! {_=app.shutdown.cancelled()=>break,_=tokio::time::sleep(std::time::Duration::from_secs(30))=>{}}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_progress_reuses_one_status_and_removes_legacy_rounds() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        let s = f.app.store.lock().unwrap();
        work(
            &s,
            "first-round",
            "backup",
            "failed",
            json!({"message":"failed"}),
        )?;
        work(
            &s,
            "second-round",
            "cloud_backup",
            "running",
            json!({"message":"syncing"}),
        )?;
        assert_eq!(
            s.db.query_row(
                "SELECT count(*) FROM work_history WHERE kind IN ('backup','cloud_backup')",
                [],
                |row| row.get::<_, i64>(0),
            )?,
            1
        );
        assert_eq!(
            s.db.query_row(
                "SELECT id,status,detail FROM work_history WHERE kind='backup'",
                [],
                |row| Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                )),
            )?,
            (
                SYNC_STATE_ID.to_string(),
                "running".to_string(),
                json!({"message":"syncing"}).to_string()
            )
        );

        s.db.execute(
            "INSERT INTO work_history(id,kind,status,detail,created_at,updated_at) VALUES('old-round','backup','failed','{}',1,1)",
            [],
        )?;
        initialize(&s.db)?;
        assert_eq!(
            s.db.query_row(
                "SELECT count(*) FROM work_history WHERE kind IN ('backup','cloud_backup')",
                [],
                |row| row.get::<_, i64>(0),
            )?,
            1
        );
        Ok(())
    }

    #[test]
    fn notifications_deduplicate_and_recover() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        let s = f.app.store.lock().unwrap();
        notice(&s, "disk", "离线", "照片", "health", true)?;
        s.db.execute("UPDATE notifications SET unread=0", [])?;
        notice(&s, "disk", "离线", "照片", "health", true)?;
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM notifications", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        assert!(
            !s.db
                .query_row("SELECT unread FROM notifications", [], |r| r
                    .get::<_, bool>(0))?
        );
        notice(&s, "disk", "恢复", "照片", "health", false)?;
        assert!(
            s.db.query_row("SELECT unread FROM notifications", [], |r| r
                .get::<_, bool>(0))?
        );
        assert!(api(&s, &f.member, "GET", &["api", "activity"], &json!({})).is_err());
        Ok(())
    }
}
