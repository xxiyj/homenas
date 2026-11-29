//! File traversal and EXIF/filename metadata indexing.
use super::{excluded, exclusions, source};
use crate::{paths, store::App};
use anyhow::Result;
use rusqlite::params;
use std::{
    collections::HashSet,
    fs,
    path::Path,
    sync::{Arc, OnceLock, atomic::Ordering},
};
pub fn is_photo(path: &Path) -> bool {
    path.extension().is_some_and(|x| {
        matches!(
            x.to_string_lossy().to_ascii_lowercase().as_str(),
            "jpg"
                | "jpeg"
                | "png"
                | "webp"
                | "gif"
                | "bmp"
                | "tif"
                | "tiff"
                | "heic"
                | "heif"
                | "avif"
        )
    })
}
const BATCH: usize = 500;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{store, test_support::Fixture};
    #[test]
    fn batched_scan_skips_unchanged_rows_and_prunes_only_deleted_files() -> Result<()> {
        let f = Fixture::new()?;
        for i in 0..520 {
            fs::write(f.root.join(format!("file-{i}.txt")), b"content")?;
        }
        image::RgbImage::new(8, 8).save(f.root.join("photo.png"))?;
        store::set_setting(
            &f.app.store.lock().unwrap(),
            "photoLocations",
            &serde_json::json!([1]),
        )?;
        scan(&f.app)?;
        let changes = {
            let s = f.app.store.lock().unwrap();
            assert_eq!(
                s.db.query_row("SELECT count(*) FROM file_names", [], |r| r
                    .get::<_, i64>(0))?,
                522
            );
            assert_eq!(
                s.db.query_row("SELECT count(*) FROM photos", [], |r| r.get::<_, i64>(0))?,
                1
            );
            s.db.total_changes()
        };
        scan(&f.app)?;
        assert_eq!(f.app.store.lock().unwrap().db.total_changes(), changes);
        fs::write(f.root.join("file-0.txt"), b"changed content size")?;
        fs::remove_file(f.root.join("file-1.txt"))?;
        fs::remove_file(f.root.join("photo.png"))?;
        scan(&f.app)?;
        let s = f.app.store.lock().unwrap();
        assert_eq!(
            s.db.query_row(
                "SELECT size FROM file_names WHERE relative_path='file-0.txt'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            20
        );
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM file_names", [], |r| r
                .get::<_, i64>(0))?,
            520
        );
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM photos", [], |r| r.get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
}

pub async fn index_loop(app: Arc<App>) {
    // notify's callback never touches SQLite or blocks the watcher thread.
    use notify::Watcher;
    let weak = Arc::downgrade(&app);
    let ignored = Arc::new(std::sync::RwLock::new(Vec::<std::path::PathBuf>::new()));
    let callback_ignored = ignored.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let (Ok(event), Some(app)) = (event, weak.upgrade()) {
            let ignored = callback_ignored.read().unwrap();
            let relevant = event.paths.is_empty()
                || event.paths.iter().any(|p| {
                    !ignored.iter().any(|d| paths::within(p, d))
                        && !p
                            .components()
                            .any(|c| c.as_os_str().to_string_lossy().starts_with(".homenas-"))
                });
            if relevant && !matches!(event.kind, notify::EventKind::Access(_)) {
                app.index.notify_one();
            }
        }
    })
    .ok();
    let mut watched = std::collections::HashSet::<std::path::PathBuf>::new();
    loop {
        let roots = {
            let s = app.store.lock().unwrap();
            *ignored.write().unwrap() = paths::protected_paths(&s);
            s.db.prepare("SELECT path FROM roots")
                .and_then(|mut q| {
                    q.query_map([], |r| r.get::<_, String>(0))?
                        .collect::<rusqlite::Result<Vec<_>>>()
                })
                .unwrap_or_default()
        };
        if let Some(watcher) = watcher.as_mut() {
            let desired = roots
                .into_iter()
                .map(std::path::PathBuf::from)
                .collect::<HashSet<_>>();
            for path in watched.difference(&desired) {
                let _ = watcher.unwatch(path);
            }
            watched.retain(|p| desired.contains(p));
            for path in desired.difference(&watched.clone()) {
                if watcher
                    .watch(path, notify::RecursiveMode::Recursive)
                    .is_ok()
                {
                    watched.insert(path.clone());
                }
            }
        }
        let a = app.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(e) = scan(&a).and_then(|_| backfill_cities(&a)) {
                tracing::warn!("索引: {e:#}");
            }
        })
        .await;
        app.background.notify_one();
        tokio::select! { _=app.shutdown.cancelled()=>break, _=app.index.notified()=>{
            // Coalesce filesystem bursts; a notification arriving during a scan is retained.
            tokio::select! {_=app.shutdown.cancelled()=>break,_=tokio::time::sleep(std::time::Duration::from_secs(2))=>{}}
        }, _=tokio::time::sleep(std::time::Duration::from_secs(3600))=>{} }
    }
}
struct Snapshot {
    instance: String,
    root: std::path::PathBuf,
    id: i64,
    protected: Vec<std::path::PathBuf>,
    exclusions: super::Exclusions,
    enabled: bool,
}
impl Snapshot {
    fn current(&self, s: &crate::store::Store) -> Result<bool> {
        Ok(s.instance == self.instance
            && self.protected == paths::protected_paths(s)
            && self.enabled == source(s, self.id)
            && self.exclusions == exclusions(s)
            && s.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM roots WHERE id=?1 AND path=?2)",
                params![self.id, self.root.to_string_lossy()],
                |r| r.get::<_, bool>(0),
            )?)
    }
}
struct Entry {
    rel: String,
    name: String,
    kind: &'static str,
    size: i64,
    mtime: i64,
    file_changed: bool,
    photo: Option<Metadata>,
}
fn flush(app: &App, snapshot: &Snapshot, batch: &mut Vec<Entry>) -> Result<bool> {
    if batch.is_empty() {
        return Ok(true);
    }
    let _gate = app.gate.blocking_read();
    let mut s = app.store.lock().unwrap();
    if !snapshot.current(&s)? {
        batch.clear();
        app.index.notify_one();
        return Ok(false);
    }
    let tx = s.db.transaction()?;
    {
        let mut file = tx.prepare_cached("INSERT INTO file_names(root_id,relative_path,name,name_fold,type,size,mtime_ms,generation) VALUES(?1,?2,?3,?4,?5,?6,?7,'batch') ON CONFLICT(root_id,relative_path) DO UPDATE SET name=excluded.name,name_fold=excluded.name_fold,type=excluded.type,size=excluded.size,mtime_ms=excluded.mtime_ms WHERE file_names.size IS NOT excluded.size OR file_names.mtime_ms!=excluded.mtime_ms OR file_names.type!=excluded.type")?;
        let mut photo = tx.prepare_cached("INSERT INTO photos(root_id,relative_path,size,mtime_ms,width,height,taken_at,time_version,time_source) VALUES(?1,?2,?3,?4,?5,?6,?7,4,?8) ON CONFLICT(root_id,relative_path) DO UPDATE SET size=excluded.size,mtime_ms=excluded.mtime_ms,width=excluded.width,height=excluded.height,taken_at=excluded.taken_at,time_source=excluded.time_source,time_version=4")?;
        for e in batch.drain(..) {
            if e.file_changed {
                file.execute(params![
                    snapshot.id,
                    e.rel,
                    e.name,
                    e.name.to_lowercase(),
                    e.kind,
                    e.size,
                    e.mtime
                ])?;
            }
            if let Some(meta) = e.photo {
                photo.execute(params![
                    snapshot.id,
                    e.rel,
                    e.size,
                    e.mtime,
                    meta.width,
                    meta.height,
                    meta.date,
                    meta.source
                ])?;
                tx.execute(
                    "DELETE FROM photo_locations WHERE root_id=?1 AND relative_path=?2",
                    params![snapshot.id, e.rel],
                )?;
                if let Some((lat, lon)) = meta.gps {
                    tx.execute("INSERT INTO photo_locations(root_id,relative_path,latitude,longitude,city_code,city_version) VALUES(?1,?2,?3,?4,?5,1)",params![snapshot.id,e.rel,lat,lon,meta.city])?;
                }
                tx.execute(
                    "DELETE FROM photo_ai_runs WHERE root_id=?1 AND relative_path=?2",
                    params![snapshot.id, e.rel],
                )?;
            }
        }
    }
    tx.commit()?;
    Ok(true)
}
fn scan(app: &Arc<App>) -> Result<()> {
    app.indexing.store(true, Ordering::Relaxed);
    struct Reset<'a>(&'a App);
    impl Drop for Reset<'_> {
        fn drop(&mut self) {
            self.0.indexing.store(false, Ordering::Relaxed);
        }
    }
    let _reset = Reset(app);
    let roots = {
        let _gate = app.gate.blocking_read();
        let s = app.store.lock().unwrap();
        s.db.prepare("SELECT id,path FROM roots")?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, root) in roots {
        if app.shutdown.is_cancelled() {
            break;
        }
        let root = std::path::PathBuf::from(root);
        if !root.is_dir() || root.ancestors().any(|p| paths::reparse(p).unwrap_or(true)) {
            continue;
        }
        let (snapshot, mut files, mut photos) = {
            let _gate = app.gate.blocking_read();
            let s = app.read()?;
            let snapshot = Snapshot {
                instance: s.instance.clone(),
                root: root.clone(),
                id,
                protected: paths::protected_paths(&s),
                exclusions: exclusions(&s),
                enabled: source(&s, id),
            };
            let files =
                s.db.prepare(
                    "SELECT relative_path,size,mtime_ms,type FROM file_names WHERE root_id=?1",
                )?
                .query_map([id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        (
                            r.get::<_, Option<i64>>(1)?.unwrap_or(0),
                            r.get::<_, i64>(2)?,
                            r.get::<_, String>(3)?,
                        ),
                    ))
                })?
                .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()?;
            let photos =
                s.db.prepare(
                    "SELECT relative_path,size,mtime_ms,time_version FROM photos WHERE root_id=?1",
                )?
                .query_map([id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        (
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                        ),
                    ))
                })?
                .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()?;
            (snapshot, files, photos)
        };
        let mut complete = true;
        let mut batch = Vec::with_capacity(BATCH);
        let mut last_flush = std::time::Instant::now();
        let walker = walkdir::WalkDir::new(&root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                e.depth() == 0
                    || (!snapshot
                        .protected
                        .iter()
                        .any(|p| paths::within(e.path(), p))
                        && !paths::reparse(e.path()).unwrap_or(true)
                        && paths::name(&e.file_name().to_string_lossy()).is_ok())
            });
        for entry in walker {
            if app.shutdown.is_cancelled() {
                complete = false;
                break;
            }
            let e = match entry {
                Ok(e) => e,
                Err(_) => {
                    complete = false;
                    continue;
                }
            };
            if e.depth() == 0 {
                continue;
            }
            let rel = e
                .path()
                .strip_prefix(&root)?
                .to_string_lossy()
                .replace('\\', "/");
            let m = match e.metadata() {
                Ok(m) => m,
                Err(_) => {
                    complete = false;
                    continue;
                }
            };
            let modified = match m.modified() {
                Ok(t) => chrono::DateTime::<chrono::Utc>::from(t),
                Err(_) => {
                    complete = false;
                    continue;
                }
            };
            let size = m.len() as i64;
            let mtime = modified.timestamp_millis();
            let kind = if e.file_type().is_dir() {
                "folder"
            } else {
                "file"
            };
            let file_changed =
                files.remove(&rel).as_ref() != Some(&(size, mtime, kind.to_string()));
            let previous = photos.remove(&rel);
            let photo = if e.file_type().is_file()
                && is_photo(e.path())
                && snapshot.enabled
                && !excluded(&snapshot.exclusions, id, &rel)
                && previous != Some((size, mtime, 4))
            {
                Some(metadata(e.path(), modified))
            } else {
                None
            };
            if file_changed || photo.is_some() {
                batch.push(Entry {
                    rel,
                    name: e.file_name().to_string_lossy().into_owned(),
                    kind,
                    size,
                    mtime,
                    file_changed,
                    photo,
                });
            }
            if batch.len() >= BATCH || last_flush.elapsed() > std::time::Duration::from_secs(1) {
                if !flush(app, &snapshot, &mut batch)? {
                    complete = false;
                    break;
                }
                last_flush = std::time::Instant::now();
            }
        }
        if !flush(app, &snapshot, &mut batch)? {
            complete = false;
        }
        if complete {
            // Only remove rows present in the original snapshot and still absent on disk.
            // A concurrent upload/scan must never be pruned by this traversal.
            let stale_files = files
                .into_iter()
                .filter(|(rel, _)| !root.join(rel).exists())
                .collect::<Vec<_>>();
            let stale_photos = photos
                .into_iter()
                .filter(|(rel, _)| {
                    !excluded(&snapshot.exclusions, id, rel) && !root.join(rel).exists()
                })
                .collect::<Vec<_>>();
            for chunk in stale_files.chunks(BATCH) {
                let _gate = app.gate.blocking_read();
                let mut s = app.store.lock().unwrap();
                if !snapshot.current(&s)? {
                    app.index.notify_one();
                    break;
                }
                let tx = s.db.transaction()?;
                for (rel, (size, mtime, kind)) in chunk {
                    tx.execute("DELETE FROM file_names WHERE root_id=?1 AND relative_path=?2 AND size=?3 AND mtime_ms=?4 AND type=?5",params![id,rel,size,mtime,kind])?;
                }
                tx.commit()?;
            }
            for chunk in stale_photos.chunks(BATCH) {
                let _gate = app.gate.blocking_read();
                let mut s = app.store.lock().unwrap();
                if !snapshot.current(&s)? {
                    app.index.notify_one();
                    break;
                }
                let tx = s.db.transaction()?;
                for (rel, (size, mtime, _)) in chunk {
                    tx.execute("DELETE FROM photos WHERE root_id=?1 AND relative_path=?2 AND size=?3 AND mtime_ms=?4",params![id,rel,size,mtime])?;
                }
                tx.commit()?;
            }
        }
    }
    Ok(())
}
fn backfill_cities(app: &App) -> Result<()> {
    loop {
        if app.shutdown.is_cancelled() {
            break;
        }
        let (instance, rows) = {
            let _gate = app.gate.blocking_read();
            let s = app.read()?;
            let rows=s.db.prepare("SELECT root_id,relative_path,latitude,longitude FROM photo_locations WHERE city_version<1 LIMIT 500")?.query_map([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,f64>(2)?,r.get::<_,f64>(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            (s.instance.clone(), rows)
        };
        if rows.is_empty() {
            break;
        }
        let rows = rows
            .into_iter()
            .map(|(id, p, lat, lon)| {
                let code = super::geography::city(lat, lon)
                    .and_then(|c| c["code"].as_str())
                    .map(str::to_owned);
                (id, p, lat, lon, code)
            })
            .collect::<Vec<_>>();
        let _gate = app.gate.blocking_read();
        let mut s = app.store.lock().unwrap();
        if s.instance != instance {
            break;
        }
        let tx = s.db.transaction()?;
        for (id, p, lat, lon, code) in rows {
            tx.execute("UPDATE photo_locations SET city_code=?5,city_version=1 WHERE root_id=?1 AND relative_path=?2 AND latitude=?3 AND longitude=?4 AND city_version<1",params![id,p,lat,lon,code])?;
        }
        tx.commit()?;
    }
    Ok(())
}
struct Metadata {
    width: Option<u32>,
    height: Option<u32>,
    date: String,
    source: String,
    gps: Option<(f64, f64)>,
    city: Option<String>,
}
fn metadata(path: &Path, mtime: chrono::DateTime<chrono::Utc>) -> Metadata {
    use chrono::TimeZone;
    let dims = image::image_dimensions(path).ok();
    let mut result = Metadata {
        width: dims.map(|x| x.0),
        height: dims.map(|x| x.1),
        date: mtime.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        source: "mtime".into(),
        gps: None,
        city: None,
    };
    let exif = fs::File::open(path).ok().and_then(|f| {
        exif::Reader::new()
            .read_from_container(&mut std::io::BufReader::new(f))
            .ok()
    });
    if let Some(exif) = exif {
        for (tag, source) in [
            (exif::Tag::DateTimeOriginal, "exif_original"),
            (exif::Tag::DateTimeDigitized, "exif_digitized"),
        ] {
            if let Some(exif::Value::Ascii(v)) =
                exif.get_field(tag, exif::In::PRIMARY).map(|f| &f.value)
            {
                if let Some(text) = v.first() {
                    if let Ok(time) = chrono::NaiveDateTime::parse_from_str(
                        &String::from_utf8_lossy(text),
                        "%Y:%m:%d %H:%M:%S",
                    ) {
                        if let Some(date) = chrono_tz::Asia::Shanghai
                            .from_local_datetime(&time)
                            .earliest()
                        {
                            result.date = date
                                .with_timezone(&chrono::Utc)
                                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                            result.source = source.into();
                            break;
                        }
                    }
                }
            }
        }
        let gps = |tag, reference, max: f64| -> Option<f64> {
            let value = exif.get_field(tag, exif::In::PRIMARY)?;
            let exif::Value::Rational(v) = &value.value else {
                return None;
            };
            if v.len() < 3 {
                return None;
            }
            let d = v[0].to_f64() + v[1].to_f64() / 60. + v[2].to_f64() / 3600.;
            let exif::Value::Ascii(r) = &exif.get_field(reference, exif::In::PRIMARY)?.value else {
                return None;
            };
            let sign = *r.first()?.first()?;
            if !d.is_finite() || d > max || d < 0. {
                return None;
            }
            match sign {
                b'S' | b'W' => Some(-d),
                b'N' | b'E' => Some(d),
                _ => None,
            }
        };
        result.gps = gps(exif::Tag::GPSLatitude, exif::Tag::GPSLatitudeRef, 90.).zip(gps(
            exif::Tag::GPSLongitude,
            exif::Tag::GPSLongitudeRef,
            180.,
        ));
    }
    if result.source == "mtime" {
        static RE: OnceLock<regex::Regex> = OnceLock::new();
        let re=RE.get_or_init(||regex::Regex::new(r"(?:^|[^0-9])(20\d{2})[-_]?([01]\d)[-_]?([0-3]\d)(?:[^0-9]?([0-2]\d)[-_:]?([0-5]\d)[-_:]?([0-5]\d))?").unwrap());
        if let Some(c) = re.captures(&path.file_name().unwrap_or_default().to_string_lossy()) {
            let text = format!(
                "{}-{}-{} {}:{}:{}",
                &c[1],
                &c[2],
                &c[3],
                c.get(4).map_or("12", |m| m.as_str()),
                c.get(5).map_or("00", |m| m.as_str()),
                c.get(6).map_or("00", |m| m.as_str())
            );
            if let Ok(time) = chrono::NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M:%S") {
                if let Some(date) = chrono_tz::Asia::Shanghai
                    .from_local_datetime(&time)
                    .earliest()
                {
                    result.date = date
                        .with_timezone(&chrono::Utc)
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                    result.source = "filename".into();
                }
            }
        }
    }
    result.city = result
        .gps
        .and_then(|(lat, lon)| super::geography::city(lat, lon))
        .and_then(|c| c["code"].as_str().map(str::to_owned));
    result
}
