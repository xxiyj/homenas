//! Bounded disk-backed ZIP generation outside the database writer lock.
use crate::{
    api::{Reply, strv},
    paths,
    store::{self, App, Store, User},
};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    io::{Read, Seek, SeekFrom, Write},
};

pub struct Archive {
    user: User,
    root_id: i64,
    selected: Vec<String>,
}
impl Archive {
    pub fn prepare(s: &Store, user: &User, root_id: i64, query: &Value) -> Result<Self> {
        let selected: Vec<String> = if query["paths"].is_string() {
            serde_json::from_str(strv(query, "paths"))?
        } else {
            vec![strv(query, "path").to_string()]
        };
        if selected.is_empty() || selected.len() > 200 {
            bail!("400:每次请选择 1 至 200 个项目");
        }
        let root = store::permission(s, user, root_id, false, false)?;
        for p in &selected {
            if p.is_empty() {
                bail!("400:请选择文件或文件夹");
            }
            paths::resolve(s, &root, p, false)?;
        }
        Ok(Self {
            user: user.clone(),
            root_id,
            selected,
        })
    }
    pub fn run(self, app: &App) -> Result<Reply> {
        let s = app.read()?;
        let root = fs::canonicalize(store::permission(
            &s,
            &self.user,
            self.root_id,
            false,
            false,
        )?)?;
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x04000000);
        }
        let output = options.open(
            s.config
                .cache_dir
                .join(format!(".homenas-archive-{}.zip", uuid::Uuid::new_v4())),
        )?;
        let mut zip = zip::ZipWriter::new(output);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .large_file(true);
        let mut seen = HashSet::new();
        let mut total = 0u64;
        for relative in &self.selected {
            let source = paths::resolve(&s, &root, relative, false)?;
            if !source.exists() {
                bail!("404:所选项目已不存在");
            }
            for entry in walkdir::WalkDir::new(&source)
                .follow_links(false)
                .into_iter()
                .filter_entry(|entry| {
                    let Ok(suffix) = entry.path().strip_prefix(&root) else {
                        return false;
                    };
                    paths::resolve(
                        &s,
                        &root,
                        &suffix.to_string_lossy().replace('\\', "/"),
                        false,
                    )
                    .is_ok()
                })
            {
                if app.shutdown.is_cancelled() {
                    bail!("503:服务正在退出");
                }
                let entry = entry?;
                let name = entry
                    .path()
                    .strip_prefix(&root)?
                    .to_string_lossy()
                    .replace('\\', "/");
                let path = paths::resolve(&s, &root, &name, false)?;
                if !seen.insert(name.to_lowercase()) {
                    continue;
                }
                if seen.len() > 100_000 {
                    bail!("413:项目超过十万，请分批下载");
                }
                if entry.file_type().is_dir() {
                    zip.add_directory(format!("{name}/"), options)?;
                    continue;
                }
                let mut input = fs::File::open(&path)?;
                let before = input.metadata()?;
                total = total.checked_add(before.len()).context("压缩包大小溢出")?;
                if total > 100 * 1024u64.pow(3) {
                    bail!("413:单次打包超过 100 GB，请分批下载");
                }
                zip.start_file(name, options)?;
                let mut buffer = vec![0; 1024 * 1024];
                let mut copied = 0;
                loop {
                    if app.shutdown.is_cancelled() {
                        bail!("503:服务正在退出");
                    }
                    let n = input.read(&mut buffer)?;
                    if n == 0 {
                        break;
                    }
                    copied += n as u64;
                    if copied > before.len() {
                        bail!("409:文件正在变化，请稍后重试");
                    }
                    zip.write_all(&buffer[..n])?;
                }
                let after = input.metadata()?;
                if copied != before.len() || after.modified()? != before.modified()? {
                    bail!("409:文件正在变化，请稍后重试");
                }
            }
        }
        let mut output = zip.finish()?;
        output.seek(SeekFrom::Start(0))?;
        let current = app.store.lock().unwrap();
        if current.instance != s.instance
            || fs::canonicalize(store::permission(
                &current,
                &self.user,
                self.root_id,
                false,
                false,
            )?)? != root
            || paths::protected_paths(&current) != paths::protected_paths(&s)
        {
            bail!("403:权限或目录已变化，请重试");
        }
        for p in &self.selected {
            paths::resolve(&current, &root, p, false)?;
        }
        Ok(Reply::Download(output, "HomeNAS-下载.zip".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_keeps_hierarchy_skips_private_files_and_rechecks_grants() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        f.grant(false, false)?;
        fs::create_dir(f.root.join("目录"))?;
        fs::write(f.root.join("目录/中文.txt"), b"zip bytes")?;
        fs::write(f.root.join("目录/.homenas-private"), b"private")?;
        let job = {
            let s = f.app.store.lock().unwrap();
            Archive::prepare(
                &s,
                &f.member,
                1,
                &serde_json::json!({"paths":"[\"目录\",\"目录/中文.txt\"]"}),
            )?
        };
        let Reply::Download(file, _) = job.run(&f.app)? else {
            unreachable!()
        };
        let mut zip = zip::ZipArchive::new(file)?;
        assert_eq!(zip.len(), 2);
        let mut bytes = String::new();
        zip.by_name("目录/中文.txt")?.read_to_string(&mut bytes)?;
        assert_eq!(bytes, "zip bytes");
        let job = {
            let s = f.app.store.lock().unwrap();
            assert!(
                Archive::prepare(&s, &f.member, 1, &serde_json::json!({"path":"../bad"})).is_err()
            );
            Archive::prepare(&s, &f.member, 1, &serde_json::json!({"path":"目录"}))?
        };
        f.app
            .store
            .lock()
            .unwrap()
            .db
            .execute("DELETE FROM root_permissions WHERE user_id=2", [])?;
        assert!(job.run(&f.app).is_err());
        Ok(())
    }
}
