//! Photo facade: shared source/access policy and endpoint routing.
mod ai;
mod collections;
mod geography;
mod index;
mod thumbnails;
mod timeline;
#[cfg(windows)]
mod windows_image;
mod workers;
use crate::{
    api::{Reply, ok, strv},
    paths,
    store::{self, App, Store, User},
};
pub use ai::{ai_config, ai_version};
use anyhow::{Result, bail};
use collections::faces;
pub use index::{index_loop, is_photo};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};
pub use thumbnails::{Thumbnail, authorize as cached_access, oriented};
pub use workers::{ai_loop, thumbnail_loop};

use timeline::decorate;
pub fn source(s: &Store, id: i64) -> bool {
    store::setting(s, "photoLocations", json!([]))
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v.as_i64() == Some(id)))
}
#[derive(PartialEq, Eq)]
pub struct Exclusions {
    names: Vec<String>,
    paths: Vec<String>,
    roots: BTreeMap<i64, String>,
}
fn path_key(value: &str) -> String {
    let value = value.replace('\\', "/");
    let value = value
        .strip_prefix("//?/UNC/")
        .map(|v| format!("//{v}"))
        .or_else(|| value.strip_prefix("//?/").map(str::to_owned))
        .unwrap_or(value);
    value.trim_end_matches('/').to_lowercase()
}
pub fn exclusions(s: &Store) -> Exclusions {
    let names = store::setting(s, "photoExcludedFolders", json!(["thumbnail"]))
        .as_array()
        .map(|v| {
            v.iter()
                .filter_map(Value::as_str)
                .map(str::to_lowercase)
                .collect()
        })
        .unwrap_or_default();
    let paths = store::setting(s, "photoExcludedPaths", json!([]))
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(path_key).collect())
        .unwrap_or_default();
    let roots =
        s.db.prepare("SELECT id,path FROM roots")
            .ok()
            .and_then(|mut q| {
                q.query_map([], |r| {
                    Ok((r.get::<_, i64>(0)?, path_key(&r.get::<_, String>(1)?)))
                })
                .ok()
                .and_then(|rows| rows.collect::<rusqlite::Result<BTreeMap<_, _>>>().ok())
            })
            .unwrap_or_default();
    Exclusions {
        names,
        paths,
        roots,
    }
}
fn excluded(exclusions: &Exclusions, id: i64, rel: &str) -> bool {
    if let Some(root) = exclusions.roots.get(&id) {
        let full = format!("{root}/{}", rel.replace('\\', "/").to_lowercase());
        if exclusions
            .paths
            .iter()
            .any(|path| full.starts_with(&format!("{path}/")))
        {
            return true;
        }
    }
    let mut components = rel.split('/').peekable();
    while let Some(component) = components.next() {
        if components.peek().is_some()
            && exclusions
                .names
                .iter()
                .any(|name| *name == component.to_lowercase())
        {
            return true;
        }
    }
    false
}
#[cfg(test)]
mod exclusion_tests {
    use super::*;
    #[test]
    fn matches_names_and_selected_paths_across_roots() {
        let exclusions = Exclusions {
            names: vec!["thumbnail".into()],
            paths: vec![path_key(r"C:\Photos\Private")],
            roots: [
                (1, path_key(r"\\?\C:\Photos")),
                (2, path_key(r"C:\Photos\Private")),
                (3, path_key(r"C:\Other")),
            ]
            .into_iter()
            .collect(),
        };
        assert!(excluded(&exclusions, 1, "private/nested/a.jpg"));
        assert!(excluded(&exclusions, 2, "a.jpg"));
        assert!(!excluded(&exclusions, 1, "private-other/a.jpg"));
        assert!(!excluded(&exclusions, 3, "private/a.jpg"));
        assert!(excluded(&exclusions, 3, "x/THUMBNAIL/a.jpg"));
    }
}
pub fn visible(s: &Store, u: &User) -> Result<Vec<i64>> {
    Ok(store::roots(s, u)?
        .iter()
        .filter_map(|r| r["id"].as_i64())
        .filter(|id| source(s, *id))
        .collect())
}
pub fn count(s: &Store, ids: &[i64]) -> Result<i64> {
    let mut n = 0;
    let names = exclusions(s);
    for id in ids {
        let mut q =
            s.db.prepare("SELECT relative_path FROM photos WHERE root_id=?1")?;
        for row in q.query_map([id], |r| r.get::<_, String>(0))? {
            if !excluded(&names, *id, &row?) {
                n += 1;
            }
        }
    }
    Ok(n)
}
pub fn api(
    app: &Arc<App>,
    s: &mut Store,
    u: &User,
    m: &str,
    p: &[&str],
    q: &Value,
    b: &Value,
) -> Result<Reply> {
    if p == ["photos", "map"] {
        return geography::map(s, u);
    }
    if p == ["photos"]
        || (p.first() == Some(&"albums") && p.get(2) == Some(&"photos") && m == "GET")
    {
        return timeline::list(s, u, p, q);
    }
    if p.first() == Some(&"photo-ai") {
        return ai::api(app, s, u, m, p);
    }
    if matches!(
        p.first().copied(),
        Some("albums" | "smart-albums" | "people" | "photo-faces")
    ) || p == ["photos", "favorite"]
    {
        return collections::api(s, u, m, p, q, b);
    }
    if p.first() == Some(&"photos") && p.len() >= 3 {
        let allowed = match p[2] {
            "original" | "thumbnail" | "preview" => p.len() == 3 && matches!(m, "GET" | "HEAD"),
            "labels" => p.len() == 3 && matches!(m, "POST" | "DELETE"),
            "ai" => {
                (p.len() == 3 && m == "GET") || (p.len() == 4 && p[3] == "reindex" && m == "POST")
            }
            _ => false,
        };
        if !allowed {
            bail!("405:照片操作的路径或请求方法无效");
        }
        let id: i64 = p[1].parse()?;
        let rel = if m == "GET" || m == "HEAD" {
            strv(q, "path")
        } else {
            strv(b, "path")
        };
        if !matches!(p[2], "thumbnail" | "preview") {
            access(s, u, id, rel)?;
        }
        match p[2] {
            "original" => {
                let root = store::permission(s, u, id, false, false)?;
                return Ok(Reply::File(paths::resolve(s, &root, rel, false)?, false));
            }
            "thumbnail" => {
                return Ok(Reply::Thumbnail(thumbnails::request_job(
                    s,
                    u,
                    id,
                    rel,
                    q["faceId"].as_str().and_then(|x| x.parse().ok()),
                    360,
                    q["v"].as_str(),
                )?));
            }
            "preview" => {
                return Ok(Reply::Thumbnail(thumbnails::request_job(
                    s,
                    u,
                    id,
                    rel,
                    None,
                    1600,
                    q["v"].as_str(),
                )?));
            }
            "labels" => {
                let label = strv(b, "label").trim();
                if label.is_empty() || label.len() > 200 {
                    bail!("标签不能为空或过长");
                }
                if m == "DELETE" {
                    s.db.execute("DELETE FROM photo_labels WHERE root_id=?1 AND relative_path=?2 AND label=?3 AND source='manual'",params![id,rel,label])?;
                } else {
                    s.db.execute("INSERT OR IGNORE INTO photo_labels(root_id,relative_path,label,confidence,source) VALUES(?1,?2,?3,1,'manual')",params![id,rel,label])?;
                }
                return ok(json!({"ok":true}));
            }
            "ai" => {
                if p.len() > 3 {
                    if !crate::components::ai_ready(s) {
                        bail!("照片 AI 组件尚未安装，请在设置中下载");
                    }
                    s.db.execute(
                        "DELETE FROM photo_ai_runs WHERE root_id=?1 AND relative_path=?2",
                        params![id, rel],
                    )?;
                    app.index.notify_one();
                    return ok(json!({"queued":true}));
                }
                let mut photo = json!({"rootId":id,"path":rel});
                decorate(s, &mut photo)?;
                photo["faces"] = json!(faces(s, id, rel)?);
                photo["text"] = json!(
                    s.db.query_row(
                        "SELECT text FROM photo_text WHERE root_id=?1 AND relative_path=?2",
                        params![id, rel],
                        |r| r.get::<_, String>(0)
                    )
                    .unwrap_or_default()
                );
                photo["run"]=json!(s.db.query_row("SELECT status,error FROM photo_ai_runs WHERE root_id=?1 AND relative_path=?2",params![id,rel],|r|Ok(json!({"status":r.get::<_,String>(0)?,"error":r.get::<_,Option<String>>(1)?}))).optional()?);
                photo["aiStatus"] = photo["run"].clone();
                photo["people"] = json!(
                    faces(s, id, rel)?
                        .into_iter()
                        .map(|mut f| {
                            f["name"] = f["personName"].clone();
                            f
                        })
                        .collect::<Vec<_>>()
                );
                return ok(photo);
            }
            _ => bail!("404:照片接口不存在"),
        }
    }
    bail!("404:照片接口不存在")
}
pub fn access(s: &Store, u: &User, id: i64, rel: &str) -> Result<()> {
    if !source(s, id) || excluded(&exclusions(s), id, rel) {
        bail!("404:该目录未设置为照片位置");
    }
    let root = store::permission(s, u, id, false, false)?;
    paths::resolve(s, &root, rel, false)?;
    let found: bool = s.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM photos WHERE root_id=?1 AND relative_path=?2)",
        params![id, rel],
        |r| r.get(0),
    )?;
    if !found {
        bail!("404:照片不在索引中");
    }
    Ok(())
}
