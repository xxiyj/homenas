use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::Instant,
};
use tokio_util::sync::CancellationToken;
#[cfg(test)]
mod permission_tests;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub database_dir: PathBuf,
    pub thumbnail_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub notes_dir: PathBuf,
    pub port: u16,
    pub lan: bool,
    pub autostart: bool,
    #[serde(default)]
    pub dav_enabled: bool,
    #[serde(default)]
    pub dav_read_only: bool,
    #[serde(default)]
    pub dav_port: u16,
}
pub struct Store {
    pub db: Connection,
    pub notes: Connection,
    pub key: zeroize::Zeroizing<Vec<u8>>,
    pub config: Config,
    pub instance: String,
}
pub struct App {
    pub store: Mutex<Store>,
    readers: Mutex<Vec<Store>>,
    pub config_path: PathBuf,
    pub base: PathBuf,
    pub started: Instant,
    pub shutdown: CancellationToken,
    pub rebind: tokio::sync::Notify,
    pub index: tokio::sync::Notify,
    pub background: tokio::sync::Notify,
    pub gate: Arc<tokio::sync::RwLock<()>>,
    pub testing: bool,
    pub dummy_password: String,
    pub auth_slots: Arc<tokio::sync::Semaphore>,
    pub credentials: Mutex<crate::security::CredentialCache>,
    pub tunnel_port: std::sync::atomic::AtomicU16,
    pub indexing: std::sync::atomic::AtomicBool,
    pub component: RwLock<Value>,
    pub frpc: Mutex<Option<std::process::Child>>,
    pub frpc_paused: std::sync::atomic::AtomicBool,
    pub frpc_error: Mutex<Option<String>>,
    pub work_busy: std::sync::atomic::AtomicBool,
    pub cloud_bandwidth: Arc<crate::cloud::BandwidthLimiter>,
    pub cloud_upload_concurrency: Arc<crate::cloud::UploadConcurrencyLimiter>,
}
pub fn open_db(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(10))?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")?;
    Ok(db)
}
fn migrate_face_schema(db: &Connection) -> Result<()> {
    // Additive Rust-profile migration; no legacy database or original photo is touched.
    let columns = db
        .prepare("PRAGMA table_info(photo_faces)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let tx = db.unchecked_transaction()?;
    if !columns.iter().any(|c| c == "quality") {
        tx.execute_batch("ALTER TABLE photo_faces ADD COLUMN quality REAL NOT NULL DEFAULT 1")?;
    }
    if !columns.iter().any(|c| c == "assignment_source") {
        tx.execute_batch(
            "ALTER TABLE photo_faces ADD COLUMN assignment_source TEXT NOT NULL DEFAULT 'ai'",
        )?;
        tx.execute("UPDATE photo_faces SET assignment_source='manual' WHERE person_id IN (SELECT id FROM ai_people WHERE name!='未命名人物')", [])?;
    }
    tx.commit()?;
    Ok(())
}
fn migrate_index_schema(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    for (table, column, definition) in [
        ("file_names", "mtime_ms", "INTEGER NOT NULL DEFAULT -1"),
        ("photo_locations", "city_code", "TEXT"),
        (
            "photo_locations",
            "city_version",
            "INTEGER NOT NULL DEFAULT 0",
        ),
    ] {
        let columns = tx
            .prepare(&format!("PRAGMA table_info({table})"))?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if !columns.iter().any(|c| c == column) {
            tx.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN {column} {definition}"
            ))?;
        }
    }
    tx.execute_batch("CREATE INDEX IF NOT EXISTS photo_locations_city ON photo_locations(city_code,root_id,relative_path); CREATE INDEX IF NOT EXISTS photos_time_path_root ON photos(taken_at DESC,relative_path,root_id)")?;
    tx.commit()?;
    Ok(())
}
#[cfg(test)]
mod face_migration_tests {
    use super::*;
    #[test]
    fn old_rust_faces_upgrade_without_losing_assignments() {
        let db = Connection::open_in_memory().unwrap();
        let schema = include_str!("../schema.sql")
            .replace("        quality REAL NOT NULL DEFAULT 1,", "")
            .replace("        assignment_source TEXT NOT NULL DEFAULT 'ai',", "");
        db.execute_batch(&schema).unwrap();
        db.execute(
            "INSERT INTO roots(id,name,path) VALUES(1,'photos','C:/photos')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO photos(root_id,relative_path,size,mtime_ms) VALUES(1,'a.jpg',1,1)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO users(id,username,password_hash,role) VALUES(1,'owner','unused','owner')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO ai_people(id,name,created_by) VALUES(1,'家人',1),(2,'未命名人物',1)",
            [],
        )
        .unwrap();
        db.execute("INSERT INTO photo_faces(id,root_id,relative_path,person_id,left,top,width,height,confidence) VALUES(7,1,'a.jpg',1,10,10,100,100,0.9),(8,1,'a.jpg',2,200,10,100,100,0.9)",[]).unwrap();
        migrate_face_schema(&db).unwrap();
        migrate_face_schema(&db).unwrap();
        let rows: Vec<(i64, i64, f64, String)> = db
            .prepare("SELECT id,person_id,quality,assignment_source FROM photo_faces ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![(7, 1, 1., "manual".into()), (8, 2, 1., "ai".into())]
        );
    }
}
impl Config {
    pub fn new(base: &Path) -> Self {
        Self {
            database_dir: base.into(),
            thumbnail_dir: base.join("thumbnails"),
            cache_dir: base.join("cache"),
            notes_dir: base.join("notes"),
            port: 4173,
            lan: false,
            autostart: false,
            dav_enabled: false,
            dav_read_only: false,
            dav_port: 4173,
        }
    }
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_write_impl(path, bytes, false)
}
pub fn atomic_write_secure(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_write_impl(path, bytes, true)
}
fn atomic_write_impl(path: &Path, bytes: &[u8], secure: bool) -> Result<()> {
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    {
        use std::io::Write;
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        if secure {
            crate::platform::secure_file(&temp)?;
        }
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    crate::platform::replace_file(&temp, path)?;
    Ok(())
}
impl App {
    pub fn open(base: PathBuf, testing: bool, port: Option<u16>) -> Result<Arc<Self>> {
        fs::create_dir_all(&base)?;
        let config_path = base.join("locations.json");
        let mut config: Config = if config_path.exists() {
            serde_json::from_slice(&fs::read(&config_path)?)?
        } else {
            Config::new(&base)
        };
        if let Some(p) = port {
            config.port = p;
        }
        for p in [
            &config.database_dir,
            &config.thumbnail_dir,
            &config.cache_dir,
            &config.notes_dir,
        ] {
            fs::create_dir_all(p)?;
        }
        let db_path = config.database_dir.join("homenas-rust.sqlite");
        if db_path.exists() {
            let inspect =
                Connection::open_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let id: i64 = inspect.query_row("PRAGMA application_id", [], |r| r.get(0))?;
            let tables: i64 = inspect.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
                [],
                |r| r.get(0),
            )?;
            if id != 0x484E5253 && (id != 0 || tables != 0) {
                bail!("目标包含非 HomeNAS Rust 数据库，拒绝修改");
            }
        }
        let db = open_db(&db_path)?;
        let app_id: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        if app_id != 0 && app_id != 0x484E5253 {
            bail!("该数据库不属于 HomeNAS Rust");
        }
        if app_id == 0 {
            let tables: i64 = db.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
                [],
                |r| r.get(0),
            )?;
            if tables != 0 {
                bail!("目标包含未知数据库，拒绝修改");
            }
            db.execute_batch("BEGIN IMMEDIATE")?;
            db.execute_batch(include_str!("../schema.sql"))?;
            db.execute_batch("PRAGMA application_id=1213092435; PRAGMA user_version=1; COMMIT;")?;
        }
        migrate_face_schema(&db)?;
        migrate_index_schema(&db)?;
        crate::security::initialize(&db)?;
        crate::activity::initialize(&db)?;
        crate::cloud::initialize(&db)?;
        crate::uploads::initialize(&db)?;
        crate::shares::initialize(&db)?;
        crate::bookmarks::initialize(&db)?;
        let key_path = config.notes_dir.join(".homenas-notes-key");
        let notes_path = config.notes_dir.join("homenas-rust-notes.sqlite");
        if notes_path.exists() {
            let inspect = Connection::open_with_flags(
                &notes_path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            let id: i64 = inspect.query_row("PRAGMA application_id", [], |r| r.get(0))?;
            let tables: i64 = inspect.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'", [], |r| r.get(0))?;
            let known: i64 = inspect.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('vault_meta','notes','images','attachments')", [], |r| r.get(0))?;
            if id != 0x484E5256 && !(id == 0 && tables == 3 && known == 3) {
                bail!("目标包含非 HomeNAS Rust 记事本数据库，拒绝修改");
            }
        }
        if notes_path.exists() && !key_path.exists() {
            bail!("记事本密钥缺失；请恢复原密钥，程序不会生成替代密钥");
        }
        if !key_path.exists() {
            use rand::RngCore;
            use std::io::Write;
            let mut key = [0u8; 32];
            rand::thread_rng().fill_bytes(&mut key);
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&key_path)?;
            crate::platform::secure_file(&key_path)?;
            f.write_all(&key)?;
            f.sync_all()?;
        }
        crate::platform::secure_file(&key_path)?;
        let key = zeroize::Zeroizing::new(fs::read(&key_path)?);
        if key.len() != 32 {
            bail!("记事本密钥长度错误");
        }
        let notes = open_db(&notes_path)?;
        let notes_version: i64 = notes.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if notes_version == 0 {
            notes.execute_batch("BEGIN IMMEDIATE")?;
            notes.execute_batch(include_str!("../notes.sql"))?;
            notes.execute_batch("PRAGMA application_id=1213092438")?;
            notes.execute_batch("COMMIT")?;
        } else if notes_version == 1 {
            notes.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS attachments(id TEXT PRIMARY KEY,note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,name TEXT NOT NULL,mime TEXT NOT NULL,payload BLOB NOT NULL,created_at INTEGER NOT NULL); CREATE INDEX IF NOT EXISTS attachments_note ON attachments(note_id); PRAGMA user_version=2; COMMIT;")?;
            notes.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS note_categories(id TEXT PRIMARY KEY,owner_uuid TEXT NOT NULL,payload BLOB NOT NULL,created_at TEXT NOT NULL,UNIQUE(owner_uuid,id)); CREATE INDEX IF NOT EXISTS note_categories_owner ON note_categories(owner_uuid); PRAGMA user_version=3; COMMIT;")?;
        } else if notes_version == 2 {
            notes.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS note_categories(id TEXT PRIMARY KEY,owner_uuid TEXT NOT NULL,payload BLOB NOT NULL,created_at TEXT NOT NULL,UNIQUE(owner_uuid,id)); CREATE INDEX IF NOT EXISTS note_categories_owner ON note_categories(owner_uuid); PRAGMA user_version=3; COMMIT;")?;
        }
        let check: Option<Vec<u8>> = notes
            .query_row("SELECT value FROM vault_meta WHERE key='check'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(check) = check {
            if crate::notes::decrypt(&key, &check, b"vault")? != b"HomeNAS Rust notes v1" {
                bail!("记事本密钥不匹配");
            }
        } else {
            notes.execute(
                "INSERT INTO vault_meta VALUES('check',?1)",
                [crate::notes::encrypt(
                    &key,
                    b"HomeNAS Rust notes v1",
                    b"vault",
                )?],
            )?;
        }
        let app = Arc::new(Self {
            readers: Mutex::new(Vec::new()),
            store: Mutex::new(Store {
                db,
                notes,
                key,
                config,
                instance: uuid::Uuid::new_v4().to_string(),
            }),
            config_path,
            base,
            started: Instant::now(),
            shutdown: CancellationToken::new(),
            rebind: tokio::sync::Notify::new(),
            index: tokio::sync::Notify::new(),
            background: tokio::sync::Notify::new(),
            gate: Arc::new(tokio::sync::RwLock::new(())),
            testing,
            dummy_password: bcrypt::hash(token(), 12)?,
            auth_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            credentials: Mutex::new(crate::security::CredentialCache::new()),
            tunnel_port: std::sync::atomic::AtomicU16::new(0),
            indexing: std::sync::atomic::AtomicBool::new(false),
            component: RwLock::new(json!({"state":"notInstalled","progress":0})),
            frpc: Mutex::new(None),
            frpc_paused: std::sync::atomic::AtomicBool::new(false),
            frpc_error: Mutex::new(None),
            work_busy: std::sync::atomic::AtomicBool::new(false),
            cloud_bandwidth: Arc::new(crate::cloud::BandwidthLimiter::new(512)),
            cloud_upload_concurrency: Arc::new(crate::cloud::UploadConcurrencyLimiter::new(
                crate::cloud::DEFAULT_UPLOAD_CONCURRENCY,
            )),
        });
        {
            let mut s = app.store.lock().unwrap();
            crate::notes::ensure_existing_categories(&mut s)?;
            app.save(&s.config)?;
            crate::paths::recover(&s)?;
            if s.config.autostart && !testing {
                crate::platform::autostart(true)?;
            }
        }
        Ok(app)
    }
    pub fn save(&self, c: &Config) -> Result<()> {
        atomic_write(&self.config_path, &serde_json::to_vec_pretty(c)?)
    }
    // Read connections are independent of the single writer. The gate protects
    // their configured database locations across profile migration.
    pub fn read(&self) -> Result<ReadStore<'_>> {
        let (config, key, instance) = {
            let s = self.store.lock().unwrap();
            (s.config.clone(), s.key.clone(), s.instance.clone())
        };
        let cached = self.readers.lock().unwrap().pop();
        let store = if let Some(s) = cached.filter(|s| {
            s.instance == instance
                && s.config.database_dir == config.database_dir
                && s.config.notes_dir == config.notes_dir
        }) {
            Store { config, key, ..s }
        } else {
            let open = |path: &Path| -> Result<Connection> {
                let db = Connection::open_with_flags(
                    path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                        | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )?;
                db.busy_timeout(std::time::Duration::from_secs(10))?;
                db.execute_batch("PRAGMA query_only=ON; PRAGMA foreign_keys=ON;")?;
                Ok(db)
            };
            Store {
                db: open(&config.database_dir.join("homenas-rust.sqlite"))?,
                notes: open(&config.notes_dir.join("homenas-rust-notes.sqlite"))?,
                key,
                config,
                instance,
            }
        };
        Ok(ReadStore {
            app: self,
            store: Some(store),
        })
    }
}
pub struct ReadStore<'a> {
    app: &'a App,
    store: Option<Store>,
}
#[cfg(test)]
mod reader_tests;
impl std::ops::Deref for ReadStore<'_> {
    type Target = Store;
    fn deref(&self) -> &Store {
        self.store.as_ref().unwrap()
    }
}
impl std::ops::DerefMut for ReadStore<'_> {
    fn deref_mut(&mut self) -> &mut Store {
        self.store.as_mut().unwrap()
    }
}
impl Drop for ReadStore<'_> {
    fn drop(&mut self) {
        let mut pool = self.app.readers.lock().unwrap();
        if pool.len() < 4 {
            pool.push(self.store.take().unwrap());
        }
    }
}
pub fn setting(s: &Store, k: &str, default: Value) -> Value {
    s.db.query_row("SELECT value FROM settings WHERE key=?1", [k], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|x| serde_json::from_str(&x).ok())
    .unwrap_or(default)
}
pub fn set_setting(s: &Store, k: &str, v: &Value) -> Result<()> {
    s.db.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![k,v.to_string()])?;
    Ok(())
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub role: String,
    pub uuid: String,
}
impl User {
    pub fn owner(&self) -> Result<()> {
        if self.role != "owner" {
            bail!("403:只有所有者可以执行此操作")
        }
        Ok(())
    }
}
pub fn user_by_id(s: &Store, id: i64) -> Result<User> {
    s.db.query_row("SELECT u.id,u.username,u.role,a.uuid FROM users u JOIN account_identities a ON a.user_id=u.id WHERE u.id=?1",[id],|r|Ok(User{id:r.get(0)?,username:r.get(1)?,role:r.get(2)?,uuid:r.get(3)?})).context("登录已失效")
}
pub fn has_owner(s: &Store) -> bool {
    s.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM users WHERE role='owner')",
        [],
        |r| r.get::<_, bool>(0),
    )
    .unwrap_or(true)
}
pub fn hash(bytes: impl AsRef<[u8]>) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}
pub fn token() -> String {
    use rand::RngCore;
    let mut b = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}
pub fn session(s: &Store, user: &User) -> Result<String> {
    let token = token();
    s.db.execute(
        "DELETE FROM sessions WHERE expires_at<?1",
        [chrono::Utc::now().timestamp_millis()],
    )?;
    s.db.execute(
        "INSERT INTO sessions VALUES(?1,?2,?3)",
        params![
            hash(&token),
            user.id,
            chrono::Utc::now().timestamp_millis() + 604800000
        ],
    )?;
    Ok(token)
}
pub fn authenticate(s: &Store, cookie: &str) -> Result<User> {
    let t = cookie
        .split(';')
        .filter_map(|x| x.trim().split_once('='))
        .find(|(k, _)| *k == "homenas_rust")
        .map(|(_, v)| v)
        .context("请先登录")?;
    let id =
        s.db.query_row(
            "SELECT user_id FROM sessions WHERE token_hash=?1 AND expires_at>?2",
            params![hash(t), chrono::Utc::now().timestamp_millis()],
            |r| r.get(0),
        )
        .context("请先登录")?;
    user_by_id(s, id)
}
pub fn roots(s: &Store, u: &User) -> Result<Vec<Value>> {
    let mut q=s.db.prepare("SELECT r.id,r.name,r.path,coalesce(p.can_write,0),coalesce(p.can_delete,0) FROM roots r LEFT JOIN root_permissions p ON p.root_id=r.id AND p.user_id=?1 WHERE ?2='owner' OR p.user_id IS NOT NULL ORDER BY r.id")?;
    Ok(q.query_map(params![u.id,u.role],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"path":if u.role=="owner" {Some(r.get::<_,String>(2)?)} else {None},"canWrite":u.role=="owner"||r.get::<_,bool>(3)?,"canDelete":u.role=="owner"||r.get::<_,bool>(4)?})))?.collect::<rusqlite::Result<Vec<_>>>()?)
}
pub fn permission(s: &Store, u: &User, root: i64, write: bool, delete: bool) -> Result<PathBuf> {
    let path: String =
        s.db.query_row("SELECT path FROM roots WHERE id=?1", [root], |r| r.get(0))
            .context("共享目录不存在")?;
    // Re-read identity/permissions at commit; cached request identity never grants authority.
    let current = user_by_id(s, u.id)?;
    if current.uuid != u.uuid {
        bail!("403:账号已失效");
    }
    if current.role != "owner" {
        let p: Option<(bool, bool)> =
            s.db.query_row(
                "SELECT can_write,can_delete FROM root_permissions WHERE user_id=?1 AND root_id=?2",
                params![u.id, root],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match p {
            Some((w, d)) if (!write || w) && (!delete || d) => {}
            _ => bail!("403:没有此目录的操作权限"),
        }
    }
    Ok(PathBuf::from(path))
}
