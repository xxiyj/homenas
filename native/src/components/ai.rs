//! AI worker isolation, cancellation and identity/version checks before persistence.
use super::{ai_ready, directory};
use crate::{api::strv, store::App};
use anyhow::{Result, bail};
use serde_json::Value;
use std::{fs, path::Path, sync::Arc, time::Duration};

pub fn analyze(app: &Arc<App>, worker: &mut Worker, id: i64, rel: &str, path: &Path) {
    if let Err(e) = analyze_inner(app, worker, id, rel, path) {
        tracing::warn!("照片 AI {id}/{rel}: {e:#}");
    }
}
fn analyze_inner(
    app: &Arc<App>,
    worker: &mut Worker,
    id: i64,
    rel: &str,
    path: &Path,
) -> Result<()> {
    use rusqlite::{OptionalExtension, params};
    let (dir, config, identity, version, instance) = {
        let _gate = app.gate.blocking_read();
        let s = app.store.lock().unwrap();
        let c = crate::photos::ai_config(&s);
        if c["enabled"] != true || c["paused"] == true || !ai_ready(&s) {
            return Ok(());
        }
        let identity: (i64, i64) = s.db.query_row(
            "SELECT size,mtime_ms FROM photos WHERE root_id=?1 AND relative_path=?2",
            params![id, rel],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let version = crate::photos::ai_version(&c);
        let done:bool=s.db.query_row("SELECT EXISTS(SELECT 1 FROM photo_ai_runs WHERE root_id=?1 AND relative_path=?2 AND model_version=?3 AND status IN ('complete','failed'))",params![id,rel,version],|r|r.get(0))?;
        if done {
            return Ok(());
        }
        s.db.execute("INSERT INTO photo_ai_runs(root_id,relative_path,model_version,status,started_at) VALUES(?1,?2,?3,'running',CURRENT_TIMESTAMP) ON CONFLICT(root_id,relative_path) DO UPDATE SET model_version=excluded.model_version,status='running',error=NULL,started_at=CURRENT_TIMESTAMP,finished_at=NULL",params![id,rel,version])?;
        (directory(&s), c, identity, version, s.instance.clone())
    };
    let out = dir.join(format!("worker-{}.json", uuid::Uuid::new_v4()));
    let _cleanup = crate::http::TempFile(out.clone());
    let result = (|| -> Result<Value> {
        worker.request(app, &dir, path, &config, &out)?;
        if fs::metadata(&out)?.len() > 8 * 1024 * 1024 {
            bail!("推理输出过大");
        }
        let v: Value = serde_json::from_slice(&fs::read(&out)?)?;
        if let Some(e) = v["error"].as_str() {
            bail!("{e}");
        }
        Ok(v["result"].clone())
    })();
    let m = fs::metadata(path)?;
    let actual = (
        m.len() as i64,
        chrono::DateTime::<chrono::Utc>::from(m.modified()?).timestamp_millis(),
    );
    let _gate = app.gate.blocking_read();
    let mut s = app.store.lock().unwrap();
    if s.instance != instance || !crate::photos::source(&s, id) {
        return Ok(());
    }
    let now: Option<(i64, i64)> =
        s.db.query_row(
            "SELECT size,mtime_ms FROM photos WHERE root_id=?1 AND relative_path=?2",
            params![id, rel],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if now != Some(identity) || actual != identity {
        return Ok(());
    }
    let current = crate::photos::ai_config(&s);
    if current != config
        || s.db
            .query_row(
                "SELECT model_version FROM photo_ai_runs WHERE root_id=?1 AND relative_path=?2",
                params![id, rel],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .as_deref()
            != Some(&version)
    {
        return Ok(());
    }
    match result {
        Err(e) => {
            s.db.execute("UPDATE photo_ai_runs SET status='failed',error=?3,finished_at=CURRENT_TIMESTAMP WHERE root_id=?1 AND relative_path=?2",params![id,rel,e.to_string().chars().take(1000).collect::<String>()])?;
        }
        Ok(v) => {
            let saved = (|| -> Result<()> {
                let owner: i64 = s.db.query_row(
                    "SELECT id FROM users WHERE role='owner' ORDER BY id LIMIT 1",
                    [],
                    |r| r.get(0),
                )?;
                let tx = s.db.transaction()?;
                if config["labels"] != false {
                    tx.execute("DELETE FROM photo_labels WHERE root_id=?1 AND relative_path=?2 AND source='ai'", params![id, rel])?;
                    for label in v["labels"].as_array().into_iter().flatten().take(20) {
                        tx.execute("INSERT OR IGNORE INTO photo_labels(root_id,relative_path,label,confidence,source) VALUES(?1,?2,?3,?4,'ai')",params![id,rel,strv(label,"label"),label["confidence"].as_f64()])?;
                    }
                }
                if config["ocr"] != false {
                    tx.execute("INSERT INTO photo_text(root_id,relative_path,text,blocks_json) VALUES(?1,?2,?3,?4) ON CONFLICT(root_id,relative_path) DO UPDATE SET text=excluded.text,blocks_json=excluded.blocks_json",params![id,rel,strv(&v,"text"),v["blocks"].to_string()])?;
                }
                if config["face"] != false {
                    crate::people_ai::save(&tx, owner, id, rel, &v["faces"])?;
                }
                tx.execute("UPDATE photo_ai_runs SET status='complete',error=NULL,finished_at=CURRENT_TIMESTAMP WHERE root_id=?1 AND relative_path=?2",params![id,rel])?;
                tx.execute("DELETE FROM ai_people WHERE name='未命名人物' AND NOT EXISTS(SELECT 1 FROM photo_faces WHERE person_id=ai_people.id)",[])?;
                tx.commit()?;
                Ok(())
            })();
            if let Err(e) = saved {
                s.db.execute("UPDATE photo_ai_runs SET status='failed',error=?3,finished_at=CURRENT_TIMESTAMP WHERE root_id=?1 AND relative_path=?2",params![id,rel,format!("保存识别结果失败：{e:#}").chars().take(1000).collect::<String>()])?;
            }
        }
    }
    Ok(())
}

// One private process serves a serial queue; a hung model is killed, never
// allowed to hold up indexing or the next worker indefinitely.
#[derive(Default)]
pub struct Worker {
    child: Option<std::process::Child>,
    dir: std::path::PathBuf,
    fingerprint: String,
    request: std::path::PathBuf,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Worker {
    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = fs::remove_file(&self.request);
    }
    fn request(
        &mut self,
        app: &App,
        dir: &Path,
        path: &Path,
        config: &Value,
        out: &Path,
    ) -> Result<()> {
        use std::os::windows::process::CommandExt;
        let fingerprint = walkdir::WalkDir::new(dir.join("models"))
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .filter_map(|e| {
                e.metadata()
                    .ok()
                    .map(|m| format!("{}:{}:{:?}", e.path().display(), m.len(), m.modified()))
            })
            .collect::<Vec<_>>()
            .join(";");
        if self.dir != dir
            || self.fingerprint != fingerprint
            || self
                .child
                .as_mut()
                .is_some_and(|c| c.try_wait().ok().flatten().is_some())
        {
            self.stop();
        }
        if self.child.is_none() {
            self.dir = dir.into();
            self.fingerprint = fingerprint;
            self.request = dir.join(format!("worker-request-{}.json", uuid::Uuid::new_v4()));
            self.child = Some(
                std::process::Command::new(std::env::current_exe()?)
                    .arg("--ai-server")
                    .arg(dir)
                    .arg(&self.request)
                    .creation_flags(0x08000000)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()?,
            );
        }
        crate::store::atomic_write(
            &self.request,
            &serde_json::to_vec(&serde_json::json!({"path":path,"config":config,"output":out}))?,
        )?;
        let start = std::time::Instant::now();
        while !out.is_file() {
            if app.shutdown.is_cancelled()
                || start.elapsed()
                    > Duration::from_secs(if config["quality"] == "fast" {
                        180
                    } else {
                        600
                    })
            {
                self.stop();
                bail!("推理中止或超时，可重新索引重试");
            }
            if let Some(status) = self.child.as_mut().unwrap().try_wait()? {
                self.stop();
                bail!("推理进程异常退出：{status}");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }
}
pub fn server(dir: &Path, request: &Path) -> Result<()> {
    let mut idle = std::time::Instant::now();
    loop {
        if request.is_file() {
            let v: Value = serde_json::from_slice(&fs::read(request)?)?;
            fs::remove_file(request)?;
            let result = crate::inference::run(
                dir,
                Path::new(v["path"].as_str().unwrap_or("")),
                &v["config"],
            );
            let output = match result {
                Ok(v) => serde_json::json!({"result":v}),
                Err(e) => serde_json::json!({"error":format!("{e:#}")}),
            };
            crate::store::atomic_write(
                Path::new(v["output"].as_str().unwrap_or("")),
                &serde_json::to_vec(&output)?,
            )?;
            idle = std::time::Instant::now();
        }
        if idle.elapsed() > Duration::from_secs(300) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
