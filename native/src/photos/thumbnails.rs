//! Bounded image decoding, orientation, previews and thumbnail cache upgrades.
use super::{is_photo, source};
use crate::{
    paths,
    store::{self, Store, User},
};
use anyhow::{Context, Result, bail};
use rusqlite::params;
use std::{fs, path::Path};
fn system_format(path: &Path) -> bool {
    path.extension().is_some_and(|v| {
        matches!(
            v.to_string_lossy().to_ascii_lowercase().as_str(),
            "heic" | "heif" | "avif"
        )
    })
}
pub fn oriented(path: &Path) -> Result<image::DynamicImage> {
    #[cfg(windows)]
    if system_format(path) {
        return orient(path, super::windows_image::decode(path)?);
    }
    let mut r = image::ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    r.limits(limits);
    orient(path, r.decode()?)
}
fn orient(path: &Path, mut img: image::DynamicImage) -> Result<image::DynamicImage> {
    if let Ok(file) = fs::File::open(path) {
        if let Ok(exif) =
            exif::Reader::new().read_from_container(&mut std::io::BufReader::new(file))
        {
            let orient = exif
                .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|v| v.value.get_uint(0))
                .unwrap_or(1);
            img.apply_orientation(
                image::metadata::Orientation::from_exif(orient as u8)
                    .unwrap_or(image::metadata::Orientation::NoTransforms),
            );
        }
    }
    Ok(img)
}
// JPEG's reduced IDCT avoids allocating and decoding every full-resolution pixel.
// Face crops keep the full-size coordinate space used by the face index.
fn display_image(path: &Path, edge: u32) -> Result<image::DynamicImage> {
    #[cfg(windows)]
    if system_format(path) {
        return oriented(path);
    }
    let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
    if reader.format() == Some(image::ImageFormat::Jpeg) {
        let mut decoder =
            jpeg_decoder::Decoder::new(std::io::BufReader::new(fs::File::open(path)?));
        decoder.set_max_decoding_buffer_size(256 * 1024 * 1024);
        decoder.read_info()?;
        let source_info = decoder.info().context("缺少 JPEG 尺寸")?;
        // Progressive JPEG also retains coefficients at the source resolution.
        // Preserve the original decoder's memory ceiling before reduced decoding.
        if u64::from(source_info.width)
            * u64::from(source_info.height)
            * source_info.pixel_format.pixel_bytes() as u64
            > 256 * 1024 * 1024
        {
            bail!("图片尺寸超过解码内存限制，仍可下载原图");
        }
        decoder.scale(edge as u16, edge as u16)?;
        let info = decoder.info().context("缺少 JPEG 尺寸")?;
        if matches!(
            info.pixel_format,
            jpeg_decoder::PixelFormat::L8 | jpeg_decoder::PixelFormat::RGB24
        ) {
            let pixels = decoder.decode()?;
            let img = match info.pixel_format {
                jpeg_decoder::PixelFormat::L8 => image::DynamicImage::ImageLuma8(
                    image::GrayImage::from_raw(info.width.into(), info.height.into(), pixels)
                        .context("无效 JPEG 像素")?,
                ),
                _ => image::DynamicImage::ImageRgb8(
                    image::RgbImage::from_raw(info.width.into(), info.height.into(), pixels)
                        .context("无效 JPEG 像素")?,
                ),
            };
            return orient(path, img);
        }
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    orient(path, reader.decode()?)
}
pub struct Thumbnail {
    pub id: i64,
    pub rel: String,
    path: std::path::PathBuf,
    pub cached: std::path::PathBuf,
    pub browser_version: Option<String>,
    crop: Option<(f64, f64, f64, f64)>,
    edge: u32,
    jpeg: bool,
    legacy: Option<std::path::PathBuf>,
}
type Crop = Option<(f64, f64, f64, f64)>;
pub fn request_job(
    s: &Store,
    u: &User,
    id: i64,
    rel: &str,
    face: Option<i64>,
    edge: u32,
    version: Option<&str>,
) -> Result<Thumbnail> {
    // Only an explicit matching source version may trust an indexed cache hit.
    // Unversioned/stale URLs must observe source changes before the next scan.
    if face.is_none() && version.is_some() {
        let job = indexed_job(s, u, id, rel, face, edge)?;
        if version == job.browser_version.as_deref() {
            return Ok(job);
        }
    }
    authorize(s, u, id, rel)?;
    display_job(s, u, id, rel, face, edge)
}
fn cache_key(
    id: i64,
    rel: &str,
    size: i64,
    mtime: i64,
    face: Option<i64>,
    crop: Crop,
    edge: u32,
) -> String {
    store::hash(format!(
        "display-v3:{id}:{rel}:{size}:{mtime}:{face:?}:{crop:?}:{edge}"
    ))
}
// Cache hits validate current account, grants, source and exclusions entirely
// against the index. They never resolve/stat the original disk.
pub fn indexed_job(
    s: &Store,
    u: &User,
    id: i64,
    rel: &str,
    face: Option<i64>,
    edge: u32,
) -> Result<Thumbnail> {
    authorize(s, u, id, rel)?;
    let (size, mtime): (i64, i64) = s.db.query_row(
        "SELECT size,mtime_ms FROM photos WHERE root_id=?1 AND relative_path=?2",
        params![id, rel],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let crop:Crop=face.map(|face|s.db.query_row("SELECT left,top,width,height FROM photo_faces WHERE id=?1 AND root_id=?2 AND relative_path=?3",params![face,id,rel],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))).transpose()?;
    let jpeg = Path::new(rel).extension().is_some_and(|e| {
        matches!(
            e.to_string_lossy().to_ascii_lowercase().as_str(),
            "jpg" | "jpeg"
        )
    });
    let cached = s.config.thumbnail_dir.join(format!(
        "{}.{}",
        cache_key(id, rel, size, mtime, face, crop, edge),
        if jpeg { "jpg" } else { "webp" }
    ));
    if cached.is_file() {
        return Ok(Thumbnail {
            id,
            rel: rel.into(),
            path: Default::default(),
            cached,
            browser_version: face.is_none().then(|| format!("{size}-{mtime}")),
            crop,
            edge,
            jpeg,
            legacy: None,
        });
    }
    display_job(s, u, id, rel, face, edge)
}
pub fn authorize(s: &Store, u: &User, id: i64, rel: &str) -> Result<()> {
    if !source(s, id) || super::excluded(&super::exclusions(s), id, rel) {
        bail!("404:照片位置不可用");
    }
    let root = store::permission(s, u, id, false, false)?;
    for part in rel.split('/') {
        paths::name(part)?;
    }
    let path = root.join(rel);
    if paths::protected_paths(s)
        .iter()
        .any(|p| paths::within(&path, p))
    {
        bail!("403:受保护位置");
    }
    let found: bool = s.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM photos WHERE root_id=?1 AND relative_path=?2)",
        params![id, rel],
        |r| r.get(0),
    )?;
    if !found {
        bail!("404:照片不在索引中");
    }
    Ok(())
}
// Never touch originals. Seven days of grace also protects newly generated
// files racing with index updates. Both obsolete thumbnails and previews expire.
pub fn cleanup(app: &crate::store::App) -> Result<()> {
    let _gate = app.gate.blocking_read();
    let (dir, rows, faces) = {
        let s = app.read()?;
        let rows =
            s.db.prepare("SELECT root_id,relative_path,size,mtime_ms FROM photos")?
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        let faces =
            s.db.prepare("SELECT id,root_id,relative_path,left,top,width,height FROM photo_faces")?
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        (
                            r.get::<_, f64>(3)?,
                            r.get::<_, f64>(4)?,
                            r.get::<_, f64>(5)?,
                            r.get::<_, f64>(6)?,
                        ),
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        (s.config.thumbnail_dir.clone(), rows, faces)
    };
    let mut keep = std::collections::HashSet::new();
    let identities: std::collections::HashMap<_, _> = rows
        .iter()
        .map(|(id, p, size, mtime)| ((*id, p.as_str()), (*size, *mtime)))
        .collect();
    for (id, p, size, mtime) in &rows {
        keep.insert(cache_key(*id, p, *size, *mtime, None, None, 360));
    }
    for (face, id, p, crop) in faces {
        if let Some((size, mtime)) = identities.get(&(id, p.as_str())) {
            keep.insert(cache_key(
                id,
                &p,
                *size,
                *mtime,
                Some(face),
                Some(crop),
                360,
            ));
        }
    }
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        if !e.file_type()?.is_file() {
            continue;
        }
        let path = e.path();
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        if stem.len() != 64
            || !stem.bytes().all(|b| b.is_ascii_hexdigit())
            || keep.contains(stem.as_ref())
        {
            continue;
        }
        if e.metadata()?.modified()?.elapsed().unwrap_or_default()
            > std::time::Duration::from_secs(7 * 86400)
        {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}
pub(super) fn display_job(
    s: &Store,
    u: &User,
    id: i64,
    rel: &str,
    face: Option<i64>,
    edge: u32,
) -> Result<Thumbnail> {
    if !source(s, id) {
        bail!("404:该目录未设为照片位置");
    }
    let root = store::permission(s, u, id, false, false)?;
    let path = paths::resolve(s, &root, rel, false)?;
    if !is_photo(&path) {
        bail!("不是照片");
    }
    let m = fs::metadata(&path)?;
    let jpeg = path.extension().is_some_and(|x| {
        matches!(
            x.to_string_lossy().to_ascii_lowercase().as_str(),
            "jpg" | "jpeg"
        )
    });
    let crop = face.map(|face| s.db.query_row("SELECT left,top,width,height FROM photo_faces WHERE id=?1 AND root_id=?2 AND relative_path=?3",params![face,id,rel],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))).transpose()?;
    let modified: chrono::DateTime<chrono::Utc> = m.modified()?.into();
    let key = cache_key(
        id,
        rel,
        m.len() as i64,
        modified.timestamp_millis(),
        face,
        crop,
        edge,
    );
    let cached = s
        .config
        .thumbnail_dir
        .join(format!("{key}.{}", if jpeg { "jpg" } else { "webp" }));
    // Re-encode old lossless JPEG thumbnails from their already oriented pixels,
    // without reading/decoding the full original again. Keep the old cache intact.
    let legacy = if edge == 360 && (!jpeg || !cached.exists()) {
        let legacy_key = store::hash(format!(
            "{id}:{rel}:{}:{:?}:{face:?}",
            m.len(),
            m.modified()?
        ));
        let existing = s.config.thumbnail_dir.join(format!("{legacy_key}.webp"));
        existing.is_file().then_some(existing)
    } else {
        None
    };
    let cached = if !jpeg {
        legacy.clone().unwrap_or(cached)
    } else {
        cached
    };
    let legacy = legacy.filter(|_| jpeg);

    Ok(Thumbnail {
        id,
        rel: rel.to_owned(),
        path,
        cached,
        // Face crops may change independently of the original file metadata.
        browser_version: if face.is_none() {
            let modified: chrono::DateTime<chrono::Utc> = m.modified()?.into();
            Some(format!("{}-{}", m.len(), modified.timestamp_millis()))
        } else {
            None
        },
        crop,
        edge,
        jpeg,
        legacy,
    })
}
impl Thumbnail {
    // Decode outside the Store mutex so photos do not block every other API.
    pub fn generate(&self) -> Result<()> {
        if self.cached.exists() {
            return Ok(());
        }
        let legacy = self.legacy.as_ref().and_then(|path| {
            let mut reader = image::ImageReader::open(path)
                .ok()?
                .with_guessed_format()
                .ok()?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(256 * 1024 * 1024);
            reader.limits(limits);
            reader.decode().ok()
        });
        let from_legacy = legacy.is_some();
        let mut img = if let Some(img) = legacy {
            Ok(img)
        } else if self.crop.is_some() {
            oriented(&self.path)
        } else {
            display_image(&self.path, self.edge)
        }
        .context("该图片格式暂不支持解码或图片已损坏，仍可下载原图")?;
        if let Some((l, t, w, h)) = self.crop.filter(|_| !from_legacy) {
            let size = ((w.max(h) * 2.5)
                .min(img.width().min(img.height()) as f64)
                .max(1.)) as u32;
            let x = (l + w / 2. - size as f64 / 2.)
                .max(0.)
                .min((img.width() - size) as f64) as u32;
            let y = (t + h / 2. - size as f64 / 2.)
                .max(0.)
                .min((img.height() - size) as f64) as u32;
            img = img.crop_imm(x, y, size, size);
        }
        let thumb = if img.width() <= self.edge && img.height() <= self.edge {
            img
        } else {
            img.thumbnail(self.edge, self.edge)
        };
        let mut out = std::io::Cursor::new(Vec::new());
        if self.jpeg {
            image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut out,
                if self.edge > 360 { 85 } else { 80 },
            )
            .encode_image(&thumb.to_rgb8())?;
        } else {
            thumb.write_to(&mut out, image::ImageFormat::WebP)?;
        }
        store::atomic_write(&self.cached, &out.into_inner())?;
        Ok(())
    }
}
#[cfg(test)]
mod thumbnail_upgrade_tests {
    use super::*;

    #[test]
    fn only_matching_version_uses_indexed_cache_before_rescan() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        f.grant(false, false)?;
        let s = f.app.store.lock().unwrap();
        store::set_setting(&s, "photoLocations", &serde_json::json!([1]))?;
        let source = f.root.join("changed.jpg");
        image::RgbImage::new(120, 80).save(&source)?;
        let metadata = fs::metadata(&source)?;
        let modified: chrono::DateTime<chrono::Utc> = metadata.modified()?.into();
        let size = metadata.len() as i64;
        let mtime = modified.timestamp_millis();
        s.db.execute(
            "INSERT INTO photos(root_id,relative_path,size,mtime_ms) VALUES(1,'changed.jpg',?1,?2)",
            params![size, mtime],
        )?;
        let old = indexed_job(&s, &f.member, 1, "changed.jpg", None, 1600)?;
        old.generate()?;
        image::RgbImage::new(300, 200).save(&source)?;
        let version = format!("{size}-{mtime}");
        let hit = request_job(&s, &f.member, 1, "changed.jpg", None, 1600, Some(&version))?;
        assert_eq!(hit.cached, old.cached);
        for version in [None, Some("stale-version")] {
            let fresh = request_job(&s, &f.member, 1, "changed.jpg", None, 1600, version)?;
            assert_ne!(fresh.cached, old.cached);
            fresh.generate()?;
            assert_eq!(
                (
                    image::open(&fresh.cached)?.width(),
                    image::open(&fresh.cached)?.height()
                ),
                (300, 200)
            );
        }
        s.db.execute("DELETE FROM root_permissions", [])?;
        assert!(request_job(&s, &f.member, 1, "changed.jpg", None, 1600, None).is_err());
        Ok(())
    }

    #[test]
    fn indexed_cache_survives_offline_source_but_not_revoked_access() -> Result<()> {
        let f = crate::test_support::Fixture::new()?;
        f.grant(false, false)?;
        let s = f.app.store.lock().unwrap();
        store::set_setting(&s, "photoLocations", &serde_json::json!([1]))?;
        s.db.execute("INSERT INTO photos(root_id,relative_path,size,mtime_ms) VALUES(1,'offline.jpg',100,123)",[])?;
        let cache = s.config.thumbnail_dir.join(format!(
            "{}.jpg",
            cache_key(1, "offline.jpg", 100, 123, None, None, 360)
        ));
        fs::write(&cache, b"cached pixels")?;
        let job = indexed_job(&s, &f.member, 1, "offline.jpg", None, 360)?;
        assert_eq!(job.cached, cache);
        assert!(job.path.as_os_str().is_empty());
        s.db.execute("DELETE FROM root_permissions", [])?;
        assert!(indexed_job(&s, &f.member, 1, "offline.jpg", None, 360).is_err());
        Ok(())
    }

    #[test]
    fn recompresses_legacy_pixels_without_recropping_or_reading_original() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let legacy = dir.path().join("legacy.webp");
        let img = image::RgbImage::from_fn(360, 180, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8])
        });
        img.save(&legacy)?;
        let previous = fs::read(&legacy)?;
        let job = Thumbnail {
            id: 1,
            rel: "source.jpg".into(),
            path: dir.path().join("not-readable.jpg"),
            cached: dir.path().join("compact.jpg"),
            browser_version: None,
            crop: Some((20., 20., 50., 50.)),
            edge: 360,
            jpeg: true,
            legacy: Some(legacy.clone()),
        };
        job.generate()?;
        assert_eq!(image::open(&job.cached)?.width(), 360);
        assert_eq!(image::open(&job.cached)?.height(), 180);
        assert!(fs::metadata(&job.cached)?.len() < previous.len() as u64);
        assert_eq!(fs::read(&legacy)?, previous);
        let cached = fs::read(&job.cached)?;
        job.generate()?;
        assert_eq!(fs::read(&job.cached)?, cached);
        Ok(())
    }

    #[test]
    fn falls_back_to_source_when_legacy_cache_is_corrupt() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.jpg");
        image::RgbImage::new(240, 120).save(&source)?;
        let legacy = dir.path().join("broken.webp");
        fs::write(&legacy, b"corrupt cache")?;
        let job = Thumbnail {
            id: 1,
            rel: "source.jpg".into(),
            path: source,
            cached: dir.path().join("compact.jpg"),
            browser_version: None,
            crop: None,
            edge: 360,
            jpeg: true,
            legacy: Some(legacy),
        };
        job.generate()?;
        let img = image::open(&job.cached)?;
        assert_eq!((img.width(), img.height()), (240, 120));
        Ok(())
    }
}
