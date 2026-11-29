//! Per-user albums/favorites and owner-managed people/face assignments.
use super::{access, excluded, exclusions, visible};
use crate::{
    api::{Reply, num, ok, strv},
    store::{Store, User},
};
use anyhow::{Context, Result, bail};
use rusqlite::params;
use serde_json::{Value, json};
pub(super) fn api(
    s: &mut Store,
    u: &User,
    m: &str,
    p: &[&str],
    q: &Value,
    b: &Value,
) -> Result<Reply> {
    if p.first() == Some(&"photo-faces") && p.len() == 3 && p[2] == "assign" && m == "POST" {
        u.owner()?;
        let face: i64 = p[1].parse()?;
        let person = num(b, "personId", 0);
        s.db.query_row("SELECT id FROM ai_people WHERE id=?1", [person], |r| {
            r.get::<_, i64>(0)
        })?;
        if s.db.execute(
            "UPDATE photo_faces SET person_id=?1,assignment_source='manual' WHERE id=?2",
            params![person, face],
        )? == 0
        {
            bail!("404:人脸不存在");
        }
        return ok(json!({"ok":true}));
    }
    if p == ["photos", "favorite"] {
        if m != "POST" {
            bail!("405:收藏操作请使用 POST");
        }
        let id = num(b, "rootId", 0);
        access(s, u, id, strv(b, "path"))?;
        let fav = b["favorite"].as_bool().unwrap_or(false);
        if fav {
            s.db.execute(
                "INSERT OR IGNORE INTO favorites VALUES(?1,?2,?3)",
                params![u.id, id, strv(b, "path")],
            )?;
        } else {
            s.db.execute(
                "DELETE FROM favorites WHERE user_id=?1 AND root_id=?2 AND relative_path=?3",
                params![u.id, id, strv(b, "path")],
            )?;
        }
        return ok(json!({"favorite":fav}));
    }
    if p.first() == Some(&"albums") {
        if p.len() == 1 && m == "GET" {
            let ids = visible(s, u)?;
            let albums=s.db.prepare("SELECT id,name,created_at FROM albums WHERE user_id=?1 ORDER BY name")?.query_map([u.id],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"created_at":r.get::<_,String>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut out = vec![];
            let names = exclusions(s);
            for mut a in albums {
                let mut n = 0;
                for id in &ids {
                    let mut q = s.db.prepare(
                        "SELECT relative_path FROM album_photos WHERE album_id=?1 AND root_id=?2",
                    )?;
                    for row in
                        q.query_map(params![a["id"].as_i64(), id], |r| r.get::<_, String>(0))?
                    {
                        if !excluded(&names, *id, &row?) {
                            n += 1;
                        }
                    }
                }
                a["photo_count"] = json!(n);
                out.push(a);
            }
            return ok(json!({"albums":out}));
        }
        if p.len() == 1 && m == "POST" {
            let name = strv(b, "name").trim();
            if name.is_empty() || name.chars().count() > 60 {
                bail!("相册名称须为 1–60 字");
            }
            s.db.execute(
                "INSERT INTO albums(user_id,name) VALUES(?1,?2)",
                params![u.id, name],
            )?;
            return ok(json!({"album":{"id":s.db.last_insert_rowid(),"name":name}}));
        }
        let album: i64 = p[1].parse()?;
        s.db.query_row(
            "SELECT id FROM albums WHERE id=?1 AND user_id=?2",
            params![album, u.id],
            |r| r.get::<_, i64>(0),
        )?;
        if p.len() == 3 && m == "POST" {
            let id = num(b, "rootId", 0);
            access(s, u, id, strv(b, "path"))?;
            s.db.execute(
                "INSERT OR IGNORE INTO album_photos VALUES(?1,?2,?3)",
                params![album, id, strv(b, "path")],
            )?;
        } else if p.len() == 3 && p[2] == "photos" && m == "DELETE" {
            let id = num(b, "rootId", num(q, "rootId", 0));
            let rel = if b["path"].is_string() {
                strv(b, "path")
            } else {
                strv(q, "path")
            };
            s.db.execute(
                "DELETE FROM album_photos WHERE album_id=?1 AND root_id=?2 AND relative_path=?3",
                params![album, id, rel],
            )?;
        } else if p.len() == 2 && m == "DELETE" {
            s.db.execute("DELETE FROM albums WHERE id=?1", [album])?;
        } else {
            bail!("404:相册操作不存在");
        }
        return ok(json!({"ok":true}));
    }
    if p.first() == Some(&"smart-albums") {
        if m == "GET" {
            let albums=s.db.prepare("SELECT id,name,query_json FROM smart_albums WHERE user_id=?1 ORDER BY name")?.query_map([u.id],|r|{let text:String=r.get(2)?;Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"queryJson":serde_json::from_str::<Value>(&text).unwrap_or(json!({}))}))})?.collect::<rusqlite::Result<Vec<_>>>()?;
            return ok(json!({"albums":albums}));
        }
        if m == "DELETE" {
            s.db.execute(
                "DELETE FROM smart_albums WHERE id=?1 AND user_id=?2",
                params![p.get(1).context("相册编号缺失")?.parse::<i64>()?, u.id],
            )?;
        } else {
            let name = strv(b, "name").trim();
            if name.is_empty() || !b["queryJson"].is_object() {
                bail!("相册名称或查询条件无效");
            }
            if m == "PATCH" {
                s.db.execute(
                    "UPDATE smart_albums SET name=?1,query_json=?2 WHERE id=?3 AND user_id=?4",
                    params![
                        name,
                        b["queryJson"].to_string(),
                        p.get(1).context("缺少相册编号")?.parse::<i64>()?,
                        u.id
                    ],
                )?;
            } else {
                s.db.execute(
                    "INSERT INTO smart_albums(user_id,name,query_json) VALUES(?1,?2,?3)",
                    params![u.id, name, b["queryJson"].to_string()],
                )?;
            }
        }
        return ok(json!({"ok":true}));
    }
    if p.first() == Some(&"people") {
        return people(s, u, m, p, q, b);
    }
    bail!("404:相册或人物接口不存在")
}
pub(super) fn faces(s: &Store, id: i64, rel: &str) -> Result<Vec<Value>> {
    Ok(s.db.prepare("SELECT f.id,f.person_id,f.left,f.top,f.width,f.height,f.confidence,p.name FROM photo_faces f LEFT JOIN ai_people p ON p.id=f.person_id WHERE f.root_id=?1 AND f.relative_path=?2")?.query_map(params![id,rel],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"personId":r.get::<_,Option<i64>>(1)?,"left":r.get::<_,f64>(2)?,"top":r.get::<_,f64>(3)?,"width":r.get::<_,f64>(4)?,"height":r.get::<_,f64>(5)?,"confidence":r.get::<_,f64>(6)?,"personName":r.get::<_,Option<String>>(7)?})))?.collect::<rusqlite::Result<Vec<_>>>()?)
}
fn people(s: &mut Store, u: &User, m: &str, p: &[&str], q: &Value, b: &Value) -> Result<Reply> {
    if m == "GET" {
        let ids = visible(s, u)?;
        let rows =
            s.db.prepare("SELECT id,name FROM ai_people ORDER BY name")?
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut people = vec![];
        let names = exclusions(s);
        for (id, name) in rows {
            let mut n = 0;
            let preferred: (Option<i64>, Option<String>) = s.db.query_row(
                "SELECT cover_root_id,cover_relative_path FROM ai_people WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let mut cover: Option<Value> = None;
            for root in &ids {
                let mut q = s.db.prepare("SELECT relative_path, MIN(id) FROM photo_faces WHERE person_id=?1 AND root_id=?2 GROUP BY relative_path")?;
                for row in q.query_map(params![id, root], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })? {
                    let (path, face) = row?;
                    if excluded(&names, *root, &path) {
                        continue;
                    }
                    n += 1;
                    if cover.is_none()
                        || (preferred.0 == Some(*root) && preferred.1.as_deref() == Some(&path))
                    {
                        cover = Some(json!({"rootId":root,"path":path,"faceId":face}));
                    }
                }
            }
            if (n > 0 || u.role == "owner")
                && name
                    .to_lowercase()
                    .contains(&strv(q, "search").to_lowercase())
            {
                if let Some(ref mut c) = cover {
                    let rel = url::form_urlencoded::byte_serialize(strv(c, "path").as_bytes())
                        .collect::<String>();
                    c["thumbnail"] = json!(format!(
                        "/api/photos/{}/thumbnail?path={rel}&faceId={}",
                        c["rootId"], c["faceId"]
                    ));
                }
                people.push(
                    json!({"id":id,"name":name,"photoCount":n,"photo_count":n,"cover":cover}),
                );
            }
        }
        people.sort_by(|a, b| {
            num(b, "photo_count", 0)
                .cmp(&num(a, "photo_count", 0))
                .then_with(|| num(a, "id", 0).cmp(&num(b, "id", 0)))
        });
        let total = people.len();
        let offset = num(q, "offset", 0).max(0) as usize;
        let limit = num(q, "limit", 48).clamp(1, 100) as usize;
        return ok(
            json!({"people":people.into_iter().skip(offset).take(limit).collect::<Vec<_>>(),"total":total,"nextOffset":if offset+limit<total{Some(offset+limit)}else{None}}),
        );
    }
    u.owner()?;
    if p.get(1) == Some(&"merge") && m == "POST" {
        let ids = b["personIds"].as_array().context("缺少人物编号")?;
        if !(2..=500).contains(&ids.len()) {
            bail!("请选择 2–500 个人物");
        }
        let target = num(b, "targetPersonId", 0);
        if !ids.iter().any(|v| v.as_i64() == Some(target)) {
            bail!("目标必须在所选人物中");
        }
        let tx = s.db.transaction()?;
        let name: String =
            tx.query_row("SELECT name FROM ai_people WHERE id=?1", [target], |r| {
                r.get(0)
            })?;
        for id in ids {
            let id = id.as_i64().context("人物编号无效")?;
            tx.query_row("SELECT id FROM ai_people WHERE id=?1", [id], |r| {
                r.get::<_, i64>(0)
            })?;
            if id != target {
                tx.execute(
                    "UPDATE photo_faces SET person_id=?1,assignment_source='manual' WHERE person_id=?2",
                    params![target, id],
                )?;
                tx.execute("DELETE FROM ai_people WHERE id=?1", [id])?;
            }
        }
        tx.execute(
            "UPDATE photo_faces SET assignment_source='manual' WHERE person_id=?1",
            [target],
        )?;
        tx.commit()?;
        return ok(json!({"id":target,"name":name}));
    }
    if p.len() == 1 {
        let name = strv(b, "name").trim();
        if name.is_empty() {
            bail!("人物名称不能为空");
        }
        s.db.execute(
            "INSERT INTO ai_people(name,created_by) VALUES(?1,?2)",
            params![name, u.id],
        )?;
        return ok(json!({"person":{"id":s.db.last_insert_rowid(),"name":name}}));
    }
    let id: i64 = p[1].parse()?;
    if m == "DELETE" {
        s.db.execute("DELETE FROM ai_people WHERE id=?1", [id])?;
    } else if p.get(2) == Some(&"merge") {
        let target = num(b, "targetId", 0);
        if target == id || target < 1 {
            bail!("目标人物无效");
        }
        let tx = s.db.transaction()?;
        tx.execute(
            "UPDATE photo_faces SET person_id=?1,assignment_source='manual' WHERE person_id=?2",
            params![target, id],
        )?;
        tx.execute("DELETE FROM ai_people WHERE id=?1", [id])?;
        tx.execute(
            "UPDATE photo_faces SET assignment_source='manual' WHERE person_id=?1",
            [target],
        )?;
        tx.commit()?;
    } else if b["cover"].is_object() {
        let root = num(&b["cover"], "rootId", 0);
        let rel = strv(&b["cover"], "path");
        access(s, u, root, rel)?;
        let found:bool=s.db.query_row("SELECT EXISTS(SELECT 1 FROM photo_faces WHERE person_id=?1 AND root_id=?2 AND relative_path=?3)",params![id,root,rel],|r|r.get(0))?;
        if !found {
            bail!("封面必须来自该人物相册");
        }
        s.db.execute(
            "UPDATE ai_people SET cover_root_id=?1,cover_relative_path=?2 WHERE id=?3",
            params![root, rel, id],
        )?;
        let mut cover = b["cover"].clone();
        let enc = url::form_urlencoded::byte_serialize(rel.as_bytes()).collect::<String>();
        cover["thumbnail"] = json!(format!("/api/photos/{root}/thumbnail?path={enc}"));
        return ok(json!({"id":id,"cover":cover}));
    } else {
        if strv(b, "name").trim().is_empty() || strv(b, "name").chars().count() > 100 {
            bail!("人物名称须为 1–100 字");
        }
        s.db.execute(
            "UPDATE ai_people SET name=?1 WHERE id=?2",
            params![strv(b, "name"), id],
        )?;
        s.db.execute(
            "UPDATE photo_faces SET assignment_source='manual' WHERE person_id=?1",
            [id],
        )?;
    }
    ok(json!({"ok":true,"id":id,"name":strv(b,"name")}))
}
