//! Space breakdown from the authorized filename index; never deletes files.
use crate::{
    api::{Reply, num, ok},
    paths,
    store::{self, Store, User},
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
pub fn analyze(s: &Store, u: &User, query: &Value) -> Result<Reply> {
    let id = num(query, "rootId", 0);
    let root = store::permission(s, u, id, false, false)?;
    let protected = paths::protected_paths(s);
    let mut types = BTreeMap::<String, (u64, u64)>::new();
    let mut folders = BTreeMap::<String, (u64, u64)>::new();
    let mut largest = Vec::new();
    let mut bytes = 0u64;
    let mut files = 0u64;
    let mut scanned = 0;
    let mut truncated = false;
    let mut statement=s.db.prepare("SELECT relative_path,COALESCE(size,0) FROM file_names WHERE root_id=?1 AND type='file' ORDER BY size DESC LIMIT 500001")?;
    for row in statement.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (path, size) = row?;
        scanned += 1;
        if scanned > 500000 {
            truncated = true;
            break;
        }
        if path.starts_with(['/', '\\'])
            || path.split(['/', '\\']).any(|p| paths::name(p).is_err())
            || protected
                .iter()
                .any(|p| paths::within(&root.join(&path), p))
        {
            continue;
        }
        let size = size.max(0) as u64;
        files += 1;
        bytes = bytes.saturating_add(size);
        let extension = Path::new(&path)
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let kind = if [
            "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "tif", "tiff", "bmp",
        ]
        .contains(&extension.as_str())
        {
            "照片"
        } else if ["mp4", "mov", "mkv", "avi", "webm", "m4v"].contains(&extension.as_str()) {
            "视频"
        } else if ["mp3", "flac", "wav", "aac", "m4a", "ogg"].contains(&extension.as_str()) {
            "音频"
        } else if [
            "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "csv",
        ]
        .contains(&extension.as_str())
        {
            "文档"
        } else if ["zip", "7z", "rar", "tar", "gz"].contains(&extension.as_str()) {
            "压缩包"
        } else {
            "其他"
        };
        let item = types.entry(kind.into()).or_default();
        item.0 += size;
        item.1 += 1;
        let folder = path
            .split_once('/')
            .map(|(name, _)| name)
            .unwrap_or("根目录文件");
        let item = folders.entry(folder.into()).or_default();
        item.0 += size;
        item.1 += 1;
        if largest.len() < 30 {
            largest.push(json!({"path":path,"size":size}));
        }
    }
    store::permission(s, u, id, false, false)?;
    let group = |items: BTreeMap<String, (u64, u64)>| {
        let mut result: Vec<Value> = items
            .into_iter()
            .map(|(name, (bytes, files))| json!({"name":name,"bytes":bytes,"files":files}))
            .collect();
        result.sort_by_key(|v| std::cmp::Reverse(v["bytes"].as_u64().unwrap_or(0)));
        result
    };
    ok(
        json!({"rootId":id,"files":files,"bytes":bytes,"types":group(types),"folders":group(folders).into_iter().take(50).collect::<Vec<_>>(),"largest":largest,"truncated":truncated,"source":"index","generatedAt":crate::activity::now()}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn analysis_hides_protected_paths_and_ungranted_roots() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        let s = f.app.store.lock().unwrap();
        for (path, size) in [
            ("照片/a.jpg", 30),
            ("video.mp4", 70),
            (".homenas-recycle/private.txt", 900),
        ] {
            s.db.execute("INSERT INTO file_names(root_id,relative_path,name,name_fold,type,size) VALUES(1,?1,?1,?1,'file',?2)",rusqlite::params![path,size])?;
        }
        assert!(analyze(&s, &f.member, &json!({"rootId":1})).is_err());
        let Reply::Json(_, data, _) = analyze(&s, &f.owner, &json!({"rootId":1}))? else {
            unreachable!()
        };
        assert_eq!(data["bytes"], 100);
        assert_eq!(data["files"], 2);
        assert_eq!(data["largest"][0]["path"], "video.mp4");
        Ok(())
    }
}
