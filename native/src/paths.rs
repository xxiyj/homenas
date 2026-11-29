use crate::store::{Store, atomic_write};
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};
pub fn name(n: &str) -> Result<()> {
    if n.is_empty()
        || n.len() > 255
        || n.ends_with(['.', ' '])
        || n.starts_with(".homenas-")
        || n.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
        || n == "."
        || n == ".."
    {
        bail!("文件名不合法");
    }
    let stem = n.split('.').next().unwrap().to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|p| {
        stem.strip_prefix(p).is_some_and(|v| {
            matches!(
                v,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    }) {
        bail!("Windows 保留文件名");
    }
    Ok(())
}
pub fn reparse(p: &Path) -> Result<bool> {
    let m = fs::symlink_metadata(p)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Ok(m.file_attributes() & 0x400 != 0)
    }
    #[cfg(not(windows))]
    {
        Ok(m.file_type().is_symlink())
    }
}
pub fn norm(p: &Path) -> String {
    p.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}
pub fn within(p: &Path, dir: &Path) -> bool {
    let p = norm(p);
    let d = norm(dir);
    p == d || p.starts_with(&(d + "\\"))
}
pub fn protected(s: &Store, p: &Path, destructive: bool) -> bool {
    protected_paths(s)
        .iter()
        .any(|d| within(p, d) || (destructive && within(d, p)))
}
// Background traversal snapshots policy once; foreground operations still read current policy.
pub fn protected_paths(s: &Store) -> Vec<PathBuf> {
    let mut paths = vec![
        s.config.database_dir.clone(),
        s.config.cache_dir.clone(),
        s.config.thumbnail_dir.clone(),
        s.config.notes_dir.clone(),
    ];
    paths.extend(
        crate::store::setting(s, "backupProtectedRoots", json!([]))
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(PathBuf::from)),
    );
    paths.extend(
        crate::store::setting(s, "protectedHistory", json!([]))
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(PathBuf::from)),
    );
    paths
}
pub fn resolve(s: &Store, root: &Path, rel: &str, destructive: bool) -> Result<PathBuf> {
    if rel.starts_with(['/', '\\']) {
        bail!("路径必须为相对路径");
    }
    for ancestor in root.ancestors() {
        if reparse(ancestor)? {
            bail!("共享目录路径不能包含链接或重解析点");
        }
    }
    let root = fs::canonicalize(root)?;
    let mut p = root.clone();
    for part in rel.split(['/', '\\']).filter(|x| !x.is_empty()) {
        name(part)?;
        p.push(part);
        if p.exists() && reparse(&p)? {
            bail!("不能访问链接或重解析点");
        }
    }
    if !within(&p, &root) || protected(s, &p, destructive) {
        bail!("不能访问应用数据或越界路径");
    }
    Ok(p)
}
pub fn validate_root(s: &Store, path: &str) -> Result<PathBuf> {
    let p = PathBuf::from(path);
    if !p.is_absolute() || !p.is_dir() {
        bail!("请选择已存在的绝对文件夹路径");
    }
    let mut at = Some(p.as_path());
    while let Some(x) = at {
        if reparse(x)? {
            bail!("文件夹路径包含链接或重解析点");
        }
        at = x.parent();
    }
    let p = fs::canonicalize(&p)?;
    if protected(s, &p, false) {
        bail!("不能共享应用数据目录");
    }
    Ok(p)
}
pub fn unique(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.into();
    }
    let parent = path.parent().unwrap();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .map(|x| format!(".{}", x.to_string_lossy()))
        .unwrap_or_default();
    for n in 1..100000 {
        let p = parent.join(format!("{stem} ({n}){ext}"));
        if !p.exists() {
            return p;
        }
    }
    path.with_file_name(uuid::Uuid::new_v4().to_string())
}
// A durable journal records destination identity. Recovery never deletes an unfamiliar object.
pub fn commit(s: &Store, temp: &Path, dest: &Path, replace: bool) -> Result<()> {
    if dest.exists() && !replace {
        bail!("目标已存在");
    }
    let id = uuid::Uuid::new_v4().to_string();
    let journal = s.config.cache_dir.join(format!("operation-{id}.json"));
    let backup = dest.with_file_name(format!(".homenas-backup-{id}"));
    atomic_write(
        &journal,
        &serde_json::to_vec(&json!({"temp":temp,"dest":dest,"backup":backup,"phase":"prepared"}))?,
    )?;
    if dest.exists() {
        fs::rename(dest, &backup)?;
    }
    if let Err(e) = fs::rename(temp, dest) {
        if backup.exists() {
            fs::rename(&backup, dest)?;
        }
        return Err(e.into());
    }
    atomic_write(
        &journal,
        &serde_json::to_vec(&json!({"temp":temp,"dest":dest,"backup":backup,"phase":"committed"}))?,
    )?;
    if backup.is_file() {
        fs::remove_file(&backup)?;
    } else if backup.is_dir() {
        fs::remove_dir_all(&backup)?;
    }
    fs::remove_file(journal)?;
    Ok(())
}
pub fn recover(s: &Store) -> Result<()> {
    for entry in fs::read_dir(&s.config.cache_dir)? {
        let p = entry?.path();
        let n = p.file_name().unwrap_or_default().to_string_lossy();
        if !n.starts_with("operation-") || !n.ends_with(".json") || n.ends_with(".recovered.json") {
            continue;
        }
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&p)?)?;
        let d = PathBuf::from(v["dest"].as_str().context("损坏的操作日志")?);
        let b = PathBuf::from(v["backup"].as_str().context("损坏的操作日志")?);
        // A destination may have been changed externally; retain backups for manual recovery.
        if b.exists() && !d.exists() {
            fs::rename(&b, &d)?;
        }
        fs::rename(&p, p.with_extension("recovered.json"))?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_names() {
        for n in [
            "..",
            "CON.txt",
            "x:y",
            "a/b",
            "a\\b",
            "name.",
            ".homenas-key",
            "COM¹.txt",
        ] {
            assert!(name(n).is_err(), "{n}");
        }
        assert!(name("中文 照片.jpg").is_ok());
    }
    #[test]
    fn boundaries() {
        assert!(!within(Path::new(r"C:\data2"), Path::new(r"C:\data")));
        assert!(within(Path::new(r"C:\data\a"), Path::new(r"c:\DATA")));
    }
}
