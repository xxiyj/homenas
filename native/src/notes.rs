use crate::store::{Store, User};
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use anyhow::{Context, Result, bail};
use rand::RngCore;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
pub fn encrypt(key: &[u8], plain: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| anyhow::anyhow!("密钥无效"))?;
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce);
    let data = cipher
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: plain, aad })
        .map_err(|_| anyhow::anyhow!("加密失败"))?;
    let mut out = vec![1];
    out.extend(nonce);
    out.extend(data);
    Ok(out)
}
pub fn decrypt(key: &[u8], data: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 29 || data[0] != 1 {
        bail!("加密数据格式无效");
    }
    Aes256Gcm::new_from_slice(key)
        .map_err(|_| anyhow::anyhow!("密钥无效"))?
        .decrypt(
            Nonce::from_slice(&data[1..13]),
            Payload {
                msg: &data[13..],
                aad,
            },
        )
        .map_err(|_| anyhow::anyhow!("解密验证失败，请检查记事本密钥及数据库完整性"))
}
pub fn aad(id: &str, owner: &str, version: i64) -> Vec<u8> {
    format!("note:{id}:{owner}:{version}").into_bytes()
}
pub fn read(s: &Store, u: &User, id: &str, full: bool) -> Result<Value> {
    let (owner, payload, ver, created, updated): (String, Vec<u8>, i64, String, String) = s
        .notes
        .query_row(
            "SELECT owner_uuid,payload,version,created_at,updated_at FROM notes WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .context("笔记不存在")?;
    if u.role != "owner" && owner != u.uuid {
        bail!("没有此笔记的访问权限");
    }
    let mut data: Value =
        serde_json::from_slice(&decrypt(&s.key, &payload, &aad(id, &owner, ver))?)?;
    let name:Option<String>=s.db.query_row("SELECT u.username FROM users u JOIN account_identities a ON a.user_id=u.id WHERE a.uuid=?1",[&owner],|r|r.get(0)).optional()?;
    data["id"] = json!(id);
    data["ownerUuid"] = json!(owner);
    data["version"] = json!(ver);
    data["createdAt"] = json!(created);
    data["updatedAt"] = json!(updated);
    data["ownerName"] = json!(name.as_deref().unwrap_or("已删除账号"));
    data["ownerDeleted"] = json!(name.is_none());
    if !full {
        data["preview"] = json!(
            plain_text(data["html"].as_str().unwrap_or(""))
                .chars()
                .take(100)
                .collect::<String>()
        );
        data.as_object_mut().unwrap().remove("html");
    }
    Ok(data)
}
fn plain_text(html: &str) -> String {
    static BREAKS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let breaks = BREAKS.get_or_init(|| {
        regex::Regex::new(r"(?i)<br\s*/?>|</(?:p|div|li|h2|h3|blockquote)>").unwrap()
    });
    let spaced = breaks.replace_all(html, " ");
    let text = ammonia::Builder::new()
        .tags(std::collections::HashSet::new())
        .clean(&spaced)
        .to_string();
    let decoded = quick_xml::escape::unescape_with(&text, |name| match name {
        "nbsp" => Some(" "),
        _ => quick_xml::escape::resolve_predefined_entity(name),
    })
    .unwrap_or_else(|_| text.as_str().into());
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn clean(id: &str, html: &str) -> String {
    let allowed: [&str; 18] = [
        "p",
        "div",
        "br",
        "b",
        "strong",
        "i",
        "em",
        "u",
        "s",
        "ul",
        "ol",
        "li",
        "blockquote",
        "h2",
        "h3",
        "img",
        "span",
        "a",
    ];
    let prefix = format!("/api/notes/{id}/images/");
    let attachment_prefix = format!("/api/notes/{id}/attachments/");
    let mut b = ammonia::Builder::new();
    b.tags(allowed.into_iter().collect())
        .generic_attributes(std::collections::HashSet::new())
        .tag_attributes(std::collections::HashMap::from([
            ("img", ["src", "alt", "data-rotation"].into_iter().collect()),
            ("a", ["href", "download", "class"].into_iter().collect()),
        ]))
        .url_schemes(std::collections::HashSet::new())
        .url_relative(ammonia::UrlRelative::PassThrough);
    b.attribute_filter(move |tag, attr, value| {
        if tag == "img" && attr == "src" {
            if value.strip_prefix(&prefix).is_some_and(|v| {
                !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            }) {
                Some(value.into())
            } else {
                None
            }
        } else if tag == "a" && attr == "href" {
            if value.strip_prefix(&attachment_prefix).is_some_and(|v| {
                !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            }) {
                Some(value.into())
            } else {
                None
            }
        } else if tag == "a" && attr == "download" {
            Some("download".into())
        } else if tag == "a" && attr == "class" {
            (value == "note-attachment").then(|| "note-attachment".into())
        } else if attr == "alt" {
            Some(value.chars().take(200).collect::<String>().into())
        } else if tag == "img" && attr == "data-rotation" {
            // Rotation is deliberately limited to quarter turns so the value
            // can be safely persisted in the encrypted note HTML.
            match value {
                "0" | "90" | "180" | "270" => Some(value.into()),
                _ => None,
            }
        } else {
            None
        }
    });
    b.clean(html).to_string()
}

fn category_records(s: &Store, owner: &str) -> Result<Vec<(String, String)>> {
    let mut stmt = s.notes.prepare(
        "SELECT id,payload FROM note_categories WHERE owner_uuid=?1 ORDER BY created_at,id",
    )?;
    let rows = stmt.query_map([owner], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
    })?;
    rows.map(|row| {
        let (id, payload) = row?;
        let name = String::from_utf8(decrypt(
            &s.key,
            &payload,
            format!("category:{owner}:{id}").as_bytes(),
        )?)?;
        Ok((id, name))
    })
    .collect()
}

fn ensure_category(s: &Store, owner: &str, name: &str) -> Result<()> {
    if name.is_empty()
        || category_records(s, owner)?
            .iter()
            .any(|(_, existing)| existing == name)
    {
        return Ok(());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let payload = encrypt(
        &s.key,
        name.as_bytes(),
        format!("category:{owner}:{id}").as_bytes(),
    )?;
    s.notes.execute(
        "INSERT INTO note_categories(id,owner_uuid,payload,created_at) VALUES(?1,?2,?3,?4)",
        params![id, owner, payload, chrono::Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

pub fn ensure_existing_categories(s: &mut Store) -> Result<()> {
    let migrated: Option<Vec<u8>> = s
        .notes
        .query_row(
            "SELECT value FROM vault_meta WHERE key='categories_backfilled'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if migrated.is_some() {
        return Ok(());
    }
    let rows = {
        let mut stmt = s
            .notes
            .prepare("SELECT id,owner_uuid,payload,version FROM notes")?;
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut categories = std::collections::BTreeSet::new();
    for (id, owner, payload, version) in rows {
        let data: Value =
            serde_json::from_slice(&decrypt(&s.key, &payload, &aad(&id, &owner, version))?)?;
        let name = data["category"].as_str().unwrap_or("").trim();
        if !name.is_empty() {
            categories.insert((owner, name.to_string()));
        }
    }
    for (owner, name) in categories {
        ensure_category(s, &owner, &name)?;
    }
    s.notes.execute(
        "INSERT OR REPLACE INTO vault_meta(key,value) VALUES('categories_backfilled',?1)",
        [encrypt(&s.key, b"v1", b"categories_backfilled")?],
    )?;
    Ok(())
}

fn update_category_for_notes(s: &mut Store, owner: &str, from: &str, to: &str) -> Result<()> {
    let rows = {
        let mut stmt = s
            .notes
            .prepare("SELECT id,payload,version FROM notes WHERE owner_uuid=?1 ORDER BY id")?;
        stmt.query_map([owner], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, payload, version) in rows {
        let mut data: Value =
            serde_json::from_slice(&decrypt(&s.key, &payload, &aad(&id, owner, version))?)?;
        if data["category"].as_str().unwrap_or("") != from {
            continue;
        }
        data["category"] = json!(to);
        let next = version + 1;
        let encrypted = encrypt(&s.key, &serde_json::to_vec(&data)?, &aad(&id, owner, next))?;
        s.notes.execute(
            "UPDATE notes SET payload=?1,version=?2,updated_at=?3 WHERE id=?4",
            params![encrypted, next, chrono::Utc::now().to_rfc3339(), id],
        )?;
    }
    Ok(())
}
pub fn api(
    s: &mut Store,
    u: &User,
    method: &str,
    p: &[&str],
    q: &Value,
    body: &Value,
) -> Result<Value> {
    if p.get(1) == Some(&"categories") {
        let requested_owner = body["ownerUuid"]
            .as_str()
            .or_else(|| q["ownerUuid"].as_str())
            .unwrap_or(&u.uuid);
        let target = if u.role == "owner" {
            requested_owner
        } else {
            &u.uuid
        };
        if p.len() == 2 && method == "GET" {
            let records = category_records(s, target)?;
            let mut result = Vec::new();
            for (id, name) in records {
                let mut count = 0_i64;
                let mut stmt = s
                    .notes
                    .prepare("SELECT id FROM notes WHERE owner_uuid=?1")?;
                for note_id in stmt.query_map([target], |row| row.get::<_, String>(0))? {
                    let note_id = note_id?;
                    if read(s, u, &note_id, true)?["category"]
                        .as_str()
                        .unwrap_or("")
                        == name
                    {
                        count += 1;
                    }
                }
                result.push(json!({"id":id,"name":name,"count":count,"ownerUuid":target}));
            }
            return Ok(json!({"categories":result}));
        }
        if p.len() == 2 && method == "POST" {
            let name = body["name"].as_str().unwrap_or("").trim();
            if name.is_empty() || name.chars().count() > 40 {
                bail!("分类名称需为 1 到 40 个字符");
            }
            if category_records(s, target)?
                .iter()
                .any(|(_, existing)| existing.eq_ignore_ascii_case(name))
            {
                bail!("分类名称已存在");
            }
            let id = uuid::Uuid::new_v4().to_string();
            let payload = encrypt(
                &s.key,
                name.as_bytes(),
                format!("category:{target}:{id}").as_bytes(),
            )?;
            s.notes.execute(
                "INSERT INTO note_categories(id,owner_uuid,payload,created_at) VALUES(?1,?2,?3,?4)",
                params![id, target, payload, chrono::Utc::now().to_rfc3339()],
            )?;
            return Ok(json!({"category":{"id":id,"name":name,"count":0,"ownerUuid":target}}));
        }
        if p.len() == 3 && (method == "PUT" || method == "DELETE") {
            let id = p[2];
            let old = category_records(s, target)?
                .into_iter()
                .find(|(category_id, _)| category_id == id)
                .context("分类不存在或无权管理")?
                .1;
            if method == "PUT" {
                let name = body["name"].as_str().unwrap_or("").trim();
                if name.is_empty() || name.chars().count() > 40 {
                    bail!("分类名称需为 1 到 40 个字符");
                }
                if category_records(s, target)?
                    .iter()
                    .any(|(other_id, existing)| {
                        other_id != id && existing.eq_ignore_ascii_case(name)
                    })
                {
                    bail!("分类名称已存在");
                }
                update_category_for_notes(s, target, &old, name)?;
                let payload = encrypt(
                    &s.key,
                    name.as_bytes(),
                    format!("category:{target}:{id}").as_bytes(),
                )?;
                s.notes.execute(
                    "UPDATE note_categories SET payload=?1 WHERE id=?2 AND owner_uuid=?3",
                    params![payload, id, target],
                )?;
                return Ok(json!({"category":{"id":id,"name":name,"ownerUuid":target}}));
            }
            update_category_for_notes(s, target, &old, "")?;
            s.notes.execute(
                "DELETE FROM note_categories WHERE id=?1 AND owner_uuid=?2",
                params![id, target],
            )?;
            return Ok(json!({"ok":true}));
        }
        bail!("不支持的分类操作");
    }
    if p.len() == 1 && method == "GET" {
        let filter = if u.role == "owner" {
            q["ownerUuid"].as_str().unwrap_or("")
        } else {
            &u.uuid
        };
        let limit = q["limit"]
            .as_str()
            .and_then(|x| x.parse::<i64>().ok())
            .unwrap_or(30)
            .clamp(1, 100);
        let offset = q["offset"]
            .as_str()
            .and_then(|x| x.parse::<i64>().ok())
            .unwrap_or(0)
            .max(0);
        let keyword = q["q"].as_str().unwrap_or("").trim().to_lowercase();
        let category_filter = q["category"]
            .as_str()
            .map(|value| value.trim().to_lowercase());
        if keyword.chars().count() > 200 {
            bail!("搜索关键词不能超过 200 个字符");
        }
        // Category labels are part of the encrypted payload, so filtering and
        // counts are computed only after decrypting authorized notes in memory.
        let mut total = 0_i64;
        let mut items = Vec::new();
        let mut category_counts = std::collections::BTreeMap::<String, i64>::new();
        let mut statement = s.notes.prepare(
            "SELECT id FROM notes WHERE ?1='' OR owner_uuid=?1 ORDER BY updated_at DESC,id",
        )?;
        let rows = statement.query_map([filter], |r| r.get::<_, String>(0))?;
        for id in rows {
            let mut note = read(s, u, &id?, true)?;
            let category = note["category"].as_str().unwrap_or("").trim().to_string();
            *category_counts.entry(category.clone()).or_default() += 1;
            if category_filter
                .as_ref()
                .is_some_and(|filter| category.to_lowercase() != *filter)
            {
                continue;
            }
            let title_matches = note["title"]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .contains(&keyword);
            let needs_text = !keyword.is_empty() && !title_matches;
            let text = needs_text.then(|| plain_text(note["html"].as_str().unwrap_or("")));
            if !keyword.is_empty()
                && !title_matches
                && !text
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&keyword)
            {
                continue;
            }
            if total >= offset && items.len() < limit as usize {
                let preview =
                    text.unwrap_or_else(|| plain_text(note["html"].as_str().unwrap_or("")));
                note["preview"] = json!(preview.chars().take(100).collect::<String>());
                note.as_object_mut().unwrap().remove("html");
                items.push(note);
            }
            total += 1;
        }
        let owners=s.notes.prepare("SELECT DISTINCT owner_uuid FROM notes")?.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().filter(|_|u.role=="owner").map(|uuid|{let name:Option<String>=s.db.query_row("SELECT username FROM users JOIN account_identities a ON a.user_id=users.id WHERE a.uuid=?1",[&uuid],|r|r.get(0)).optional().unwrap_or(None);json!({"uuid":uuid,"username":name.as_deref().unwrap_or("已删除账号"),"deleted":name.is_none()})}).collect::<Vec<_>>();
        let categories = category_counts
            .into_iter()
            .map(|(name, count)| json!({"name":name,"count":count}))
            .collect::<Vec<_>>();
        return Ok(json!({"items":items,"total":total,"owners":owners,"categories":categories}));
    }
    let creating = p.len() == 1 && method == "POST";
    let id = if creating {
        uuid::Uuid::new_v4().to_string()
    } else {
        p.get(1).context("笔记不存在")?.to_string()
    };
    let old = if creating {
        None
    } else {
        Some(read(s, u, &id, true)?)
    };
    if method == "GET" {
        return Ok(json!({"note":old}));
    }
    if let Some(ref old) = old {
        if body["version"].as_i64() != old["version"].as_i64() {
            bail!("409:笔记已被其他窗口更新，请重新加载");
        }
    }
    if method == "DELETE" {
        s.notes.execute("DELETE FROM notes WHERE id=?1", [&id])?;
        return Ok(json!({"ok":true}));
    }
    if method != "POST" && method != "PUT" {
        bail!("不支持的操作");
    }
    let owner = old
        .as_ref()
        .and_then(|x| x["ownerUuid"].as_str())
        .unwrap_or(&u.uuid);
    let ver = old
        .as_ref()
        .and_then(|x| x["version"].as_i64())
        .unwrap_or(0)
        + 1;
    let now = chrono::Utc::now().to_rfc3339();
    let title = body["title"]
        .as_str()
        .unwrap_or("新笔记")
        .chars()
        .take(200)
        .collect::<String>();
    let html = body["html"].as_str().unwrap_or("");
    if html.len() > 2 * 1024 * 1024 {
        bail!("笔记内容过大");
    }
    let category = body["category"]
        .as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .take(40)
        .collect::<String>();
    ensure_category(s, owner, &category)?;
    let data = json!({"title":title,"html":clean(&id,html),"category":category});
    let payload = encrypt(&s.key, &serde_json::to_vec(&data)?, &aad(&id, owner, ver))?;
    s.notes.execute("INSERT INTO notes(id,owner_uuid,payload,version,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?5) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload,version=excluded.version,updated_at=excluded.updated_at",params![id,owner,payload,ver,now])?;
    Ok(json!({"note":read(s,u,&id,true)?}))
}
pub fn image_upload(s: &Store, u: &User, id: &str, bytes: &[u8]) -> Result<Value> {
    read(s, u, id, true)?;
    if bytes.len() > 10 * 1024 * 1024 {
        bail!("图片不能超过 10 MiB");
    }
    let format = image::guess_format(bytes)?;
    if !matches!(
        format,
        image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP
    ) {
        bail!("仅支持 JPEG、PNG、WebP");
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(160_000_000);
    reader.limits(limits);
    let decoded = reader.decode()?;
    if u64::from(decoded.width()) * u64::from(decoded.height()) > 40_000_000 {
        bail!("图片分辨率过大");
    }
    let image_id = uuid::Uuid::new_v4().to_string();
    let data = serde_json::to_vec(
        &json!({"mime":format.to_mime_type(),"bytes":base64::Engine::encode(&base64::engine::general_purpose::STANDARD,bytes)}),
    )?;
    let payload = encrypt(&s.key, &data, format!("image:{id}:{image_id}").as_bytes())?;
    s.notes.execute(
        "INSERT INTO images VALUES(?1,?2,?3,?4)",
        params![image_id, id, payload, chrono::Utc::now().timestamp_millis()],
    )?;
    Ok(json!({"image":{"id":image_id,"url":format!("/api/notes/{id}/images/{image_id}")}}))
}
pub fn image_read(s: &Store, u: &User, id: &str, image: &str) -> Result<(String, Vec<u8>)> {
    read(s, u, id, true)?;
    let bytes: Vec<u8> = s.notes.query_row(
        "SELECT payload FROM images WHERE note_id=?1 AND id=?2",
        params![id, image],
        |r| r.get(0),
    )?;
    let v: Value = serde_json::from_slice(&decrypt(
        &s.key,
        &bytes,
        format!("image:{id}:{image}").as_bytes(),
    )?)?;
    Ok((
        v["mime"].as_str().context("图片格式错误")?.into(),
        base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            v["bytes"].as_str().context("图片数据错误")?,
        )?,
    ))
}
pub fn attachment_upload(
    s: &Store,
    u: &User,
    id: &str,
    name: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<Value> {
    read(s, u, id, true)?;
    if bytes.len() > 100 * 1024 * 1024 {
        bail!("文件不能超过 100 MiB");
    }
    let attachment_id = uuid::Uuid::new_v4().to_string();
    let safe_name = name.chars().take(200).collect::<String>();
    let safe_mime = if mime.len() <= 200 {
        mime
    } else {
        "application/octet-stream"
    };
    let data = serde_json::to_vec(
        &json!({"name":safe_name,"mime":safe_mime,"bytes":base64::Engine::encode(&base64::engine::general_purpose::STANDARD,bytes)}),
    )?;
    let payload = encrypt(
        &s.key,
        &data,
        format!("attachment:{id}:{attachment_id}").as_bytes(),
    )?;
    s.notes.execute(
        "INSERT INTO attachments VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            attachment_id,
            id,
            safe_name,
            safe_mime,
            payload,
            chrono::Utc::now().timestamp_millis()
        ],
    )?;
    Ok(
        json!({"attachment":{"id":attachment_id,"name":safe_name,"url":format!("/api/notes/{id}/attachments/{attachment_id}")}}),
    )
}
pub fn attachment_read(
    s: &Store,
    u: &User,
    id: &str,
    attachment: &str,
) -> Result<(String, String, Vec<u8>)> {
    read(s, u, id, true)?;
    let (name, mime, payload): (String, String, Vec<u8>) = s.notes.query_row(
        "SELECT name,mime,payload FROM attachments WHERE note_id=?1 AND id=?2",
        params![id, attachment],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let v: Value = serde_json::from_slice(&decrypt(
        &s.key,
        &payload,
        format!("attachment:{id}:{attachment}").as_bytes(),
    )?)?;
    Ok((
        mime,
        name,
        base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            v["bytes"].as_str().context("附件数据错误")?,
        )?,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encrypted_identity() {
        let k = [42; 32];
        let data = encrypt(&k, b"private note", b"note:a:user:1").unwrap();
        assert_eq!(
            decrypt(&k, &data, b"note:a:user:1").unwrap(),
            b"private note"
        );
        assert!(decrypt(&k, &data, b"note:a:user:2").is_err());
        assert!(decrypt(&[1; 32], &data, b"note:a:user:1").is_err());
    }
    #[test]
    fn searchable_visible_text() {
        assert_eq!(
            plain_text("<p>中文<b>正文</b>&amp; &#65;</p><div>第二段<br>下一行&nbsp;结束</div>"),
            "中文正文& A 第二段 下一行 结束"
        );
        assert_eq!(
            plain_text(
                "<img src=\"/api/notes/a/images/secret\"><script>hidden</script><p>visible</p>"
            ),
            "visible"
        );
    }
    #[test]
    fn sanitization() {
        let x = clean(
            "a",
            "<script>alert(1)</script><img src=\"https://evil/a\" onerror=\"x\"><img src=\"/api/notes/a/images/abc-123\"><b>ok</b>",
        );
        assert!(!x.contains("evil"));
        assert!(!x.contains("onerror"));
        assert!(x.contains("/api/notes/a/images/abc-123"));
    }
    #[test]
    fn image_rotation_is_limited_to_quarter_turns() {
        let x = clean(
            "a",
            "<img src=\"/api/notes/a/images/abc-123\" data-rotation=\"90\"><img src=\"/api/notes/a/images/def-456\" data-rotation=\"45\">",
        );
        assert!(x.contains("data-rotation=\"90\""));
        assert!(!x.contains("data-rotation=\"45\""));
    }

    #[test]
    fn encrypted_categories_round_trip_and_filter() {
        let fixture = crate::test_support::Fixture::new().unwrap();
        let mut store = fixture.app.store.lock().unwrap();
        let create = |store: &mut Store, title: &str, category: &str| {
            api(
                store,
                &fixture.owner,
                "POST",
                &["notes"],
                &json!({}),
                &json!({"title":title,"category":category,"html":"<p>private</p>"}),
            )
            .unwrap()["note"]["id"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let journal = create(&mut store, "日常记录", "生活");
        create(&mut store, "购物清单", "生活");
        create(&mut store, "工作安排", "工作");

        let listed = api(
            &mut store,
            &fixture.owner,
            "GET",
            &["notes"],
            &json!({"limit":"30","offset":"0","category":"生活"}),
            &json!({}),
        )
        .unwrap();
        assert_eq!(listed["total"], 2);
        assert!(
            listed["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["category"] == "生活")
        );
        assert_eq!(listed["categories"].as_array().unwrap().len(), 2);
        let old_note = read(&store, &fixture.owner, &journal, true).unwrap();
        assert_eq!(old_note["category"], "生活");

        let uncategorized = api(
            &mut store,
            &fixture.owner,
            "GET",
            &["notes"],
            &json!({"limit":"30","offset":"0","category":""}),
            &json!({}),
        )
        .unwrap();
        assert_eq!(uncategorized["total"], 0);
    }

    #[test]
    fn category_crud_renames_and_preserves_notes_on_delete() {
        let fixture = crate::test_support::Fixture::new().unwrap();
        let mut store = fixture.app.store.lock().unwrap();
        let id = api(
            &mut store,
            &fixture.owner,
            "POST",
            &["notes"],
            &json!({}),
            &json!({"title":"分类管理保留笔记","category":"项目","html":"<p>正文</p>"}),
        )
        .unwrap()["note"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let categories = api(
            &mut store,
            &fixture.owner,
            "GET",
            &["notes", "categories"],
            &json!({}),
            &json!({}),
        )
        .unwrap();
        let category_id = categories["categories"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(categories["categories"][0]["count"], 1);
        api(
            &mut store,
            &fixture.owner,
            "PUT",
            &["notes", "categories", &category_id],
            &json!({}),
            &json!({"name":"进行中"}),
        )
        .unwrap();
        let renamed = read(&store, &fixture.owner, &id, true).unwrap();
        assert_eq!(renamed["category"], "进行中");
        api(
            &mut store,
            &fixture.owner,
            "DELETE",
            &["notes", "categories", &category_id],
            &json!({}),
            &json!({}),
        )
        .unwrap();
        let preserved = read(&store, &fixture.owner, &id, true).unwrap();
        assert_eq!(preserved["title"], "分类管理保留笔记");
        assert_eq!(preserved["category"], "");
    }
}
