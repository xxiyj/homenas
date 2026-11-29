//! Isolated in-process fixtures: no listeners, background workers or user profile.
use crate::store::{self, App, User};
use anyhow::Result;
use rusqlite::params;
use std::{fs, path::PathBuf, sync::Arc};

pub struct Fixture {
    pub app: Arc<App>,
    pub root: PathBuf,
    pub owner: User,
    pub member: User,
    // Dropped after the database connections, including on Windows.
    _dir: tempfile::TempDir,
}
impl Fixture {
    pub fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("shared 中文");
        fs::create_dir(&root)?;
        fs::write(root.join("readme.txt"), b"original")?;
        let app = App::open(dir.path().join("profile"), true, Some(4173))?;
        let (owner, member) = {
            let s = app.store.lock().unwrap();
            let password = bcrypt::hash("fixture-password", 4)?;
            s.db.execute("INSERT INTO users(id,username,password_hash,role) VALUES(1,'owner',?1,'owner'),(2,'member',?1,'member')", [&password])?;
            s.db.execute(
                "INSERT INTO roots(id,name,path) VALUES(1,'shared',?1)",
                [root.to_string_lossy().as_ref()],
            )?;
            (store::user_by_id(&s, 1)?, store::user_by_id(&s, 2)?)
        };
        Ok(Self {
            app,
            root,
            owner,
            member,
            _dir: dir,
        })
    }
    pub fn grant(&self, write: bool, delete: bool) -> Result<()> {
        self.app.store.lock().unwrap().db.execute(
            "INSERT INTO root_permissions(user_id,root_id,can_write,can_delete) VALUES(2,1,?1,?2) ON CONFLICT(user_id,root_id) DO UPDATE SET can_write=excluded.can_write,can_delete=excluded.can_delete",
            params![write, delete],
        )?;
        Ok(())
    }
    pub fn cookie(&self, user: &User) -> Result<String> {
        Ok(format!(
            "homenas_rust={}",
            store::session(&self.app.store.lock().unwrap(), user)?
        ))
    }
}
