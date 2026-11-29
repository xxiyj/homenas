//! Permission-filtered SQL selection, pagination, cursors and photo decoration.
use super::{excluded, exclusions, visible};
use crate::{
    api::{Reply, num, ok, strv},
    store::{self, Store, User},
};
use anyhow::{Context, Result, bail};
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[cfg(test)]
mod tests;
// Keep library-wide work limited to scalar filtering/counts. JSON, URLs and AI
// metadata are materialized only after SQLite has selected the requested page.
fn photo_selection(
    s: &Store,
    u: &User,
    filters: &Value,
) -> Result<(String, Vec<rusqlite::types::Value>)> {
    use rusqlite::functions::FunctionFlags;
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    let names = exclusions(s);
    s.db.create_scalar_function("photo_excluded", 2, flags, move |ctx| {
        Ok(excluded(&names, ctx.get(0)?, &ctx.get::<String>(1)?))
    })?;
    s.db.create_scalar_function("photo_contains", 2, flags, |ctx| {
        Ok(ctx
            .get::<String>(0)?
            .to_lowercase()
            .contains(&ctx.get::<String>(1)?))
    })?;
    s.db.create_scalar_function("photo_name", 1, flags, |ctx| {
        Ok(ctx
            .get::<String>(0)?
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned())
    })?;
    let ids = visible(s, u)?
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let mut clause =
        format!("p.root_id IN ({ids}) AND NOT photo_excluded(p.root_id,p.relative_path)");
    let mut values = Vec::new();
    let mut add = |sql: &str, value: rusqlite::types::Value| {
        values.push(value);
        clause.push_str(" AND ");
        clause.push_str(&sql.replace('?', &format!("?{}", values.len())));
    };
    if num(filters, "favorite", 0) == 1 {
        add(
            "EXISTS(SELECT 1 FROM favorites f WHERE f.user_id=? AND f.root_id=p.root_id AND f.relative_path=p.relative_path)",
            u.id.into(),
        );
    }
    for (key, table, column) in [
        ("albumId", "album_photos", "album_id"),
        ("personId", "photo_faces", "person_id"),
    ] {
        let id = num(filters, key, 0);
        if id > 0 {
            add(
                &format!(
                    "EXISTS(SELECT 1 FROM {table} x WHERE x.{column}=? AND x.root_id=p.root_id AND x.relative_path=p.relative_path)"
                ),
                id.into(),
            );
        }
    }
    if filters["hasLocation"] == true || strv(filters, "hasLocation") == "1" {
        add("l.latitude IS NOT NULL AND ?", 1.into());
    }
    for (key, sql) in [
        ("cityCode", "l.city_code=?"),
        ("from", "p.taken_at>=?"),
        ("before", "p.taken_at<?"),
        ("q", "photo_contains(photo_name(p.relative_path),?)"),
        (
            "label",
            "EXISTS(SELECT 1 FROM photo_labels x WHERE x.root_id=p.root_id AND x.relative_path=p.relative_path AND x.label=?)",
        ),
        (
            "text",
            "EXISTS(SELECT 1 FROM photo_text x WHERE x.root_id=p.root_id AND x.relative_path=p.relative_path AND photo_contains(x.text,?))",
        ),
    ] {
        let value = strv(filters, key);
        if !value.is_empty() {
            add(
                sql,
                if key == "q" || key == "text" {
                    value.to_lowercase()
                } else {
                    value.to_owned()
                }
                .into(),
            );
        }
    }
    Ok((
        format!(
            "FROM photos p INDEXED BY photos_time_path_root LEFT JOIN photo_locations l ON l.root_id=p.root_id AND l.relative_path=p.relative_path WHERE {clause}"
        ),
        values,
    ))
}

pub(super) fn decorate(s: &Store, photo: &mut Value) -> Result<()> {
    let id = num(photo, "rootId", 0);
    let rel = strv(photo, "path").to_owned();
    let labels=s.db.prepare_cached("SELECT label,confidence,source FROM photo_labels WHERE root_id=?1 AND relative_path=?2")?.query_map(params![id,rel],|r|Ok(json!({"label":r.get::<_,String>(0)?,"confidence":r.get::<_,Option<f64>>(1)?,"source":r.get::<_,String>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    photo["labels"] = json!(labels);
    photo["textPreview"] = json!(
        s.db.prepare_cached("SELECT text FROM photo_text WHERE root_id=?1 AND relative_path=?2",)?
            .query_row(params![id, rel], |r| r.get::<_, String>(0))
            .unwrap_or_default()
            .chars()
            .take(200)
            .collect::<String>()
    );
    Ok(())
}

pub(super) fn list(s: &Store, u: &User, p: &[&str], q: &Value) -> Result<Reply> {
    let mut filters = q.clone();
    if p.first() == Some(&"albums") {
        filters["albumId"] = json!(p[1]);
    }
    let smart = num(&filters, "smartAlbumId", 0);
    if smart > 0 {
        let query: String = s.db.query_row(
            "SELECT query_json FROM smart_albums WHERE id=?1 AND user_id=?2",
            params![smart, u.id],
            |r| r.get(0),
        )?;
        let query: Value = serde_json::from_str(&query)?;
        for (k, v) in query.as_object().context("智能相册查询无效")? {
            filters[k] = v.clone();
        }
    }
    let album = num(&filters, "albumId", 0);
    if album > 0 {
        s.db.query_row(
            "SELECT id FROM albums WHERE id=?1 AND user_id=?2",
            params![album, u.id],
            |r| r.get::<_, i64>(0),
        )
        .context("相册不存在")?;
    }
    let (selection, values) = photo_selection(s, u, &filters)?;
    let mut years: BTreeMap<i32, usize> = BTreeMap::new();
    let tz = strv(q, "timeZone")
        .parse::<chrono_tz::Tz>()
        .unwrap_or(chrono_tz::Asia::Shanghai);
    let want_summary = strv(q, "timeline") == "1"
        || q["timeline"] == 1
        || (strv(q, "cursor").is_empty() && num(q, "page", 0) == 0 && q.get("timeline").is_none());
    let mut total = 0;
    if want_summary {
        let mut summary = s.db.prepare(&format!("SELECT p.taken_at {selection}"))?;
        for date in summary.query_map(rusqlite::params_from_iter(&values), |r| {
            r.get::<_, Option<String>>(0)
        })? {
            total += 1;
            if let Some(date) = date? {
                if let Ok(date) = chrono::DateTime::parse_from_rfc3339(&date) {
                    use chrono::Datelike;
                    *years.entry(date.with_timezone(&tz).year()).or_default() += 1;
                }
            }
        }
    }
    let limit = num(q, "limit", 48).clamp(1, 100) as usize;
    let page = num(q, "page", 0).max(0) as usize;
    let mut offset = page.saturating_mul(limit);
    let mut fingerprint_filters = filters.clone();
    // Summary flags affect response metadata, not which photos the cursor selects.
    for key in ["cursor", "page", "limit", "timeline"] {
        fingerprint_filters.as_object_mut().unwrap().remove(key);
    }
    let fingerprint = store::hash(format!("{}:{}", u.uuid, fingerprint_filters));
    if !strv(q, "cursor").is_empty() {
        let bytes = base64::Engine::decode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            strv(q, "cursor"),
        )?;
        let cursor: Value = serde_json::from_slice(&bytes)?;
        let position = num(&cursor, "offset", -1);
        let sig = store::hash(format!("{}:{fingerprint}:{position}", s.instance));
        if strv(&cursor, "signature") != sig || position < 0 {
            bail!("无效的照片游标");
        }
        offset = position as usize;
    }
    let mut page_values = values;
    page_values.push(u.id.into());
    let user_param = page_values.len();
    page_values.push(((limit + 1) as i64).into());
    let limit_param = page_values.len();
    page_values.push((offset.min(i64::MAX as usize) as i64).into());
    let offset_param = page_values.len();
    let mut query = s.db.prepare(&format!(
            "SELECT p.root_id,p.relative_path,p.size,p.mtime_ms,p.width,p.height,p.taken_at,p.time_source,
             EXISTS(SELECT 1 FROM favorites f WHERE f.root_id=p.root_id AND f.relative_path=p.relative_path AND f.user_id=?{user_param}),l.latitude,l.longitude
             {selection} ORDER BY p.taken_at DESC,p.relative_path,p.root_id LIMIT ?{limit_param} OFFSET ?{offset_param}"
        ))?;
    let mut items = query.query_map(rusqlite::params_from_iter(&page_values), |r| {
            let id: i64 = r.get(0)?;
            let path: String = r.get(1)?;
            let size: i64 = r.get(2)?;
            let mtime: i64 = r.get(3)?;
            let encoded = url::form_urlencoded::byte_serialize(path.as_bytes()).collect::<String>();
            Ok(json!({"rootId":id,"path":path,"name":path.rsplit('/').next(),"size":size,
                "width":r.get::<_,Option<i64>>(4)?,"height":r.get::<_,Option<i64>>(5)?,
                "takenAt":r.get::<_,Option<String>>(6)?,"timeSource":r.get::<_,Option<String>>(7)?,
                "favorite":r.get::<_,bool>(8)?,"latitude":r.get::<_,Option<f64>>(9)?,"longitude":r.get::<_,Option<f64>>(10)?,
                "original":format!("/api/photos/{id}/original?path={encoded}"),
                "thumbnail":format!("/api/photos/{id}/thumbnail?path={encoded}&v={size}-{mtime}")}))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
    let next = if items.len() > limit {
        let pos = offset + limit;
        Some(base64::Engine::encode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            serde_json::to_vec(
                &json!({"offset":pos,"signature":store::hash(format!("{}:{fingerprint}:{pos}",s.instance))}),
            )?,
        ))
    } else {
        None
    };
    items.truncate(limit);
    for photo in &mut items {
        decorate(s, photo)?;
    }
    return ok(
        json!({"items":items,"total":if want_summary{json!(total)}else{Value::Null},"summaryIncluded":want_summary,"page":page,"limit":limit,"nextCursor":next,
            "years":years.into_iter().rev().map(|(year,count)|json!({"year":year,"count":count})).collect::<Vec<_>>()}),
    );
}
