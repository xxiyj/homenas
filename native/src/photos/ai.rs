//! Photo AI configuration and queue/status API; inference runs in components.
use super::{excluded, exclusions, source, visible};
use crate::{
    api::{Reply, ok},
    store::{self, App, Store, User},
};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc};
pub fn ai_config(s: &Store) -> Value {
    let mut v = store::setting(
        s,
        "photoAI",
        json!({"enabled":false,"paused":false,"face":true,"ocr":true,"labels":true}),
    );
    v["modelDir"] = json!(s.config.cache_dir.join("components/models"));
    v["modelVersion"] = json!(crate::components::photo_ai_model_version());
    if v["quality"] != "fast" {
        v["quality"] = json!("accurate");
    }
    v
}
pub fn ai_version(c: &Value) -> String {
    store::hash(format!(
        "{}:{}:{}:{}:{}",
        c["modelVersion"], c["face"], c["ocr"], c["labels"], c["quality"]
    ))
}

#[cfg(test)]
mod tests {
    use super::ai_version;
    use serde_json::json;

    #[test]
    fn photo_ai_processing_version_is_stable_and_tracks_settings() {
        let config = json!({
            "modelVersion": crate::components::photo_ai_model_version(),
            "face": true,
            "ocr": true,
            "labels": true,
            "quality": "accurate"
        });
        let first = ai_version(&config);
        assert_eq!(first, ai_version(&config));

        let mut changed = config.clone();
        changed["quality"] = json!("fast");
        assert_ne!(first, ai_version(&changed));
        changed = config.clone();
        changed["modelVersion"] = json!("next-model-manifest");
        assert_ne!(first, ai_version(&changed));
    }
}

pub(super) fn api(app: &Arc<App>, s: &Store, u: &User, m: &str, p: &[&str]) -> Result<Reply> {
    if p.get(1) == Some(&"status") {
        let config = ai_config(s);
        let version = ai_version(&config);
        let mut counts = json!({"complete":0,"failed":0,"queued":0,"running":0,"faces":0,"people":0,"labels":0,"text":0});
        let enabled = config["enabled"] == true;
        let mut total = 0;
        let names = exclusions(s);
        let ids = visible(s, u)?;
        let mut errors = vec![];
        let mut current = Value::Null;
        let mut query = s.db.prepare("SELECT p.root_id,p.relative_path,r.model_version,r.status,r.error FROM photos p LEFT JOIN photo_ai_runs r ON r.root_id=p.root_id AND r.relative_path=p.relative_path ORDER BY r.finished_at DESC")?;
        let rows = query.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        for row in rows {
            let (root, path, v, status, error) = row?;
            if !ids.contains(&root) || excluded(&names, root, &path) {
                continue;
            }
            total += 1;
            let status = if v.as_deref() == Some(version.as_str()) {
                status.as_deref().unwrap_or("queued")
            } else {
                "queued"
            };
            if ["complete", "failed", "running", "queued"].contains(&status) {
                counts[status] = json!(counts[status].as_u64().unwrap_or(0) + 1);
            }
            if status == "running" {
                current = json!({"rootId":root,"path":path});
            }
            if status == "failed" && errors.len() < 5 {
                errors.push(json!({"rootId":root,"path":path,"error":error}));
            }
        }
        let mut people = HashSet::new();
        for (k, t) in [
            ("faces", "photo_faces"),
            ("labels", "photo_labels"),
            ("text", "photo_text"),
        ] {
            for root in &ids {
                let mut query = s.db.prepare(&format!(
                    "SELECT relative_path,{} FROM {t} WHERE root_id=?1",
                    if k == "faces" { "person_id" } else { "NULL" }
                ))?;
                for row in query.query_map([root], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
                })? {
                    let (path, person) = row?;
                    if excluded(&names, *root, &path) {
                        continue;
                    }
                    counts[k] = json!(counts[k].as_u64().unwrap_or(0) + 1);
                    if let Some(id) = person {
                        people.insert(id);
                    }
                }
            }
        }
        counts["people"] = json!(people.len());
        let active = counts["running"].as_u64().unwrap_or(0);
        let waiting = counts["queued"].as_u64().unwrap_or(0);
        return ok(
            json!({"config":config,"total":total,"modelDir":s.config.cache_dir.join("components/models"),
                "modelState":if crate::components::ai_ready(s){json!({"ready":true,"reason":"组件已安装"})}else{json!({"ready":false,"reason":"AI 组件尚未安装，基础照片功能可用"})},
                "queue":{"capacity":64,"active":active,"waiting":waiting,"enabled":enabled},"currentTask":current,
                "counts":counts.as_object().unwrap().iter().map(|(status,count)|json!({"status":status,"count":count})).collect::<Vec<_>>(),
                "recentErrors":errors,"components":crate::components::status(app,s)}),
        );
    }
    u.owner()?;
    if m != "POST" || p.len() != 2 {
        bail!("405:AI 操作请使用 POST");
    }
    let mut config = ai_config(s);
    match p.get(1).copied().unwrap_or("") {
        "pause" => config["paused"] = json!(true),
        "resume" => config["paused"] = json!(false),
        "reindex" => {
            if !crate::components::ai_ready(s) {
                bail!("请先安装照片 AI 组件");
            }
            if config["enabled"] != true || config["paused"] == true {
                bail!("请先启用照片 AI 并关闭暂停，再重新分析");
            }
            s.db.execute("DELETE FROM photo_ai_runs", [])?;
            let names = exclusions(s);
            let mut queued = 0;
            for row in
                s.db.prepare("SELECT root_id,relative_path FROM photos")?
                    .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            {
                let (root, path) = row?;
                if source(s, root) && !excluded(&names, root, &path) {
                    queued += 1;
                }
            }
            app.index.notify_one();
            return ok(json!({"ok":true,"queued":queued}));
        }
        _ => bail!("404:AI 接口不存在"),
    };
    store::set_setting(s, "photoAI", &config)?;
    app.index.notify_one();
    return ok(json!({"ok":true}));
}
