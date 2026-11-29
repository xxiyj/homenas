//! Independent, bounded background queues. No model/image decoding runs in indexing.
use crate::{
    components, paths,
    store::{self, App},
};
use anyhow::Result;
use rusqlite::params;
use std::{sync::Arc, time::Duration};

fn batch(app: &App, cursor: &(i64, String), ai: bool) -> Result<Vec<(i64, String)>> {
    let _gate = app.gate.blocking_read();
    let s = app.read()?;
    let config = super::ai_config(&s);
    if ai && (config["enabled"] != true || config["paused"] == true || !components::ai_ready(&s)) {
        return Ok(vec![]);
    }
    let version = super::ai_version(&config);
    let sql = if ai {
        "SELECT p.root_id,p.relative_path FROM photos p WHERE (p.root_id,p.relative_path)>(?1,?2) AND NOT EXISTS(SELECT 1 FROM photo_ai_runs r WHERE r.root_id=p.root_id AND r.relative_path=p.relative_path AND r.model_version=?3 AND r.status IN ('complete','failed')) ORDER BY p.root_id,p.relative_path LIMIT 64"
    } else {
        "SELECT root_id,relative_path FROM photos WHERE (root_id,relative_path)>(?1,?2) AND ?3 IS NOT NULL ORDER BY root_id,relative_path LIMIT 64"
    };
    Ok(s.db
        .prepare(sql)?
        .query_map(params![cursor.0, cursor.1, version], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}
pub async fn ai_loop(app: Arc<App>) {
    let mut worker = components::Worker::default();
    let mut cursor = (0, String::new());
    loop {
        if app.shutdown.is_cancelled() {
            break;
        }
        let a = app.clone();
        let (w, c, more) = tokio::task::spawn_blocking(move || {
            let mut worker = worker;
            let mut cursor = cursor;
            let rows = batch(&a, &cursor, true).unwrap_or_default();
            let more = !rows.is_empty();
            for (id, rel) in rows {
                if a.shutdown.is_cancelled() {
                    break;
                }
                cursor = (id, rel.clone());
                let path = (|| -> Result<_> {
                    let _gate = a.gate.blocking_read();
                    let s = a.store.lock().unwrap();
                    if !super::source(&s, id) || super::excluded(&super::exclusions(&s), id, &rel) {
                        anyhow::bail!("excluded");
                    }
                    let root: String =
                        s.db.query_row("SELECT path FROM roots WHERE id=?1", [id], |r| r.get(0))?;
                    paths::resolve(&s, std::path::Path::new(&root), &rel, false)
                })();
                if let Ok(path) = path {
                    components::analyze(&a, &mut worker, id, &rel, &path);
                }
            }
            (worker, cursor, more)
        })
        .await
        .expect("AI queue task");
        worker = w;
        cursor = c;
        if !more {
            cursor = (0, String::new());
            tokio::select! {_=app.shutdown.cancelled()=>break,_=app.background.notified()=>{},_=tokio::time::sleep(Duration::from_secs(30))=>{}}
        } else {
            tokio::task::yield_now().await;
        }
    }
}
pub async fn thumbnail_loop(app: Arc<App>) {
    let mut cursor = (0, String::new());
    let mut failures = std::collections::HashMap::<std::path::PathBuf, std::time::Instant>::new();
    let mut last_cleanup = std::time::Instant::now() - Duration::from_secs(3600);
    loop {
        if app.shutdown.is_cancelled() {
            break;
        }
        let a = app.clone();
        let (c, more, f) = tokio::task::spawn_blocking(move || {
            let mut failures = failures;
            failures.retain(|_, t| t.elapsed() < Duration::from_secs(86400));
            let mut cursor = cursor;
            let rows = batch(&a, &cursor, false).unwrap_or_default();
            let more = !rows.is_empty();
            for (id, rel) in rows {
                if a.shutdown.is_cancelled() {
                    break;
                }
                cursor = (id, rel.clone());
                // At most one background decoder; interactive requests keep their slots.
                let _gate = a.gate.blocking_read();
                let job = (|| -> Result<_> {
                    let s = a.store.lock().unwrap();
                    let owner: i64 = s.db.query_row(
                        "SELECT id FROM users WHERE role='owner' LIMIT 1",
                        [],
                        |r| r.get(0),
                    )?;
                    let u = store::user_by_id(&s, owner)?;
                    super::thumbnails::indexed_job(&s, &u, id, &rel, None, 360)
                })();
                if let Ok(job) = job {
                    if !job.cached.is_file()
                        && !failures.contains_key(&job.cached)
                        && job.generate().is_err()
                    {
                        if failures.len() >= 2048 {
                            failures.clear();
                        }
                        failures.insert(job.cached, std::time::Instant::now());
                    }
                }
            }
            (cursor, more, failures)
        })
        .await
        .expect("thumbnail queue task");
        cursor = c;
        failures = f;
        if !more {
            cursor = (0, String::new());
            if last_cleanup.elapsed() >= Duration::from_secs(3600) {
                let a = app.clone();
                let _ = tokio::task::spawn_blocking(move || super::thumbnails::cleanup(&a)).await;
                last_cleanup = std::time::Instant::now();
            }
            tokio::select! {_=app.shutdown.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(60))=>{}}
        } else {
            tokio::task::yield_now().await;
        }
    }
}
