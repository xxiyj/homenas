use super::*;

pub struct FileOperation {
    user: User,
    source_root: i64,
    source: String,
    target_root: i64,
    target: String,
    moving: bool,
}

impl FileOperation {
    pub fn prepare(s: &Store, user: &User, id: i64, body: &Value, moving: bool) -> Result<Self> {
        let job = Self {
            user: user.clone(),
            source_root: id,
            source: strv(body, "path").into(),
            target_root: num(body, "targetRootId", id),
            target: strv(body, "targetPath").into(),
            moving,
        };
        job.resolve(s)?;
        Ok(job)
    }

    fn resolve(&self, s: &Store) -> Result<(PathBuf, PathBuf)> {
        if self.source.trim_matches(['/', '\\']).is_empty()
            || self.target.trim_matches(['/', '\\']).is_empty()
        {
            bail!("400:不能移动或覆盖共享目录");
        }
        let root = store::permission(s, &self.user, self.source_root, self.moving, self.moving)?;
        let source = paths::resolve(s, &root, &self.source, self.moving)?;
        let root = store::permission(s, &self.user, self.target_root, true, false)?;
        let target = paths::resolve(s, &root, &self.target, true)?;
        if paths::within(&target, &source) || paths::within(&source, &target) {
            bail!("400:源和目标不能重叠");
        }
        if target.exists() {
            bail!("409:目标已存在，请更换名称");
        }
        if !source.exists() {
            bail!("404:源项目不存在");
        }
        if !target.parent().is_some_and(|p| p.is_dir()) {
            bail!("400:目标文件夹不存在");
        }
        Ok((source, target))
    }

    pub fn run(self, app: &App) -> Result<Reply> {
        let s = app.read()?;
        let (source, target) = self.resolve(&s)?;
        let temp =
            Temporary(target.with_file_name(format!(".homenas-copy-{}", uuid::Uuid::new_v4())));
        if source.is_dir() {
            fs::create_dir(&temp.0)?;
            for entry in walkdir::WalkDir::new(&source)
                .follow_links(false)
                .min_depth(1)
            {
                if app.shutdown.is_cancelled() {
                    bail!("503:服务正在退出");
                }
                let entry = entry?;
                if paths::reparse(entry.path())? {
                    bail!("403:不能复制链接或重解析点");
                }
                let suffix = entry.path().strip_prefix(&source)?;
                let relative = format!(
                    "{}/{}",
                    self.source.trim_end_matches(['/', '\\']),
                    suffix.to_string_lossy().replace('\\', "/")
                );
                let root =
                    store::permission(&s, &self.user, self.source_root, self.moving, self.moving)?;
                paths::resolve(&s, &root, &relative, self.moving)?;
                let dest = temp.0.join(suffix);
                if entry.file_type().is_dir() {
                    fs::create_dir(dest)?;
                } else {
                    copy_file(entry.path(), &dest)?;
                }
            }
        } else {
            copy_file(&source, &temp.0)?;
        }
        // Keep the final authorization check and commit serialized with permission edits.
        let current = app.store.lock().unwrap();
        if current.instance != s.instance
            || paths::protected_paths(&current) != paths::protected_paths(&s)
            || self.resolve(&current)? != (source, target.clone())
        {
            bail!("409:目录或权限已变更，请重试");
        }
        paths::commit(&current, &temp.0, &target, false)?;
        if self.moving {
            // Preserve the source in the existing recycle system after the copy commits.
            if let Err(error) =
                crate::recycle::put(&current, &self.user, self.source_root, &self.source)
            {
                tracing::warn!("Move retained source after destination commit: {error:#}");
                app.index.notify_one();
                return ok(json!({"ok":true,"sourceRetained":true}));
            }
        }
        app.index.notify_one();
        ok(json!({"ok":true,"sourceRetained":false}))
    }
}

fn copy_file(source: &std::path::Path, dest: &std::path::Path) -> Result<()> {
    fs::copy(source, dest)?;
    fs::OpenOptions::new().write(true).open(dest)?.sync_all()?;
    Ok(())
}

struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        if self.0.is_dir() {
            let _ = fs::remove_dir_all(&self.0);
        } else {
            let _ = fs::remove_file(&self.0);
        }
    }
}
