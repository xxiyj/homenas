use crate::{
    paths,
    store::{self, App, Store, User},
};
use anyhow::{Context, Result, bail};
use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use base64::Engine;
use serde_json::Value;
use std::{fs, path::PathBuf, sync::Arc};
#[cfg(test)]
mod tests;
fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn locate(
    s: &Store,
    u: &User,
    path: &str,
    write: bool,
    delete: bool,
) -> Result<(i64, String, PathBuf)> {
    let rest = path
        .strip_prefix("/webdav/")
        .context("403:不能修改 WebDAV 根目录")?;
    let (id, rel) = rest.split_once('/').unwrap_or((rest, ""));
    let id = id.parse()?;
    let root = store::permission(s, u, id, write, delete)?;
    Ok((id, rel.to_owned(), paths::resolve(s, &root, rel, delete)?))
}
// Resolve Destination through exactly the same permission/path policy as requests.
fn destination(s: &Store, u: &User, headers: &HeaderMap) -> Result<(i64, String, PathBuf)> {
    let dest = headers
        .get("Destination")
        .and_then(|v| v.to_str().ok())
        .context("缺少 Destination")?;
    let url = url::Url::parse(dest)?;
    if url.authority()
        != headers
            .get("Host")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    {
        bail!("403:不支持跨服务器复制");
    }
    let decoded = percent_encoding::percent_decode_str(url.path()).decode_utf8()?;
    locate(s, u, &decoded, true, true)
}
fn prop(href: &str, name: &str, path: Option<&std::path::Path>) -> Result<String> {
    let meta = path.map(fs::metadata).transpose()?;
    let dir = meta.as_ref().is_none_or(|m| m.is_dir());
    let href = format!(
        "{}{}",
        href.trim_end_matches('/'),
        if dir { "/" } else { "" }
    );
    let len = meta.as_ref().map_or(0, |m| m.len());
    Ok(format!(
        "<d:response><d:href>{}</d:href><d:propstat><d:prop><d:displayname>{}</d:displayname><d:resourcetype>{}</d:resourcetype><d:getcontentlength>{len}</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>",
        xml(&href),
        xml(name),
        if dir { "<d:collection/>" } else { "" }
    ))
}
pub async fn handle(
    app: Arc<App>,
    req: Request,
    path: String,
    _q: Value,
    headers: HeaderMap,
    source: String,
    guard: tokio::sync::OwnedRwLockReadGuard<()>,
) -> Result<Response> {
    let method = req.method().as_str().to_owned();
    {
        let s = app.store.lock().unwrap();
        if !s.config.dav_enabled || !store::has_owner(&s) {
            bail!("404:WebDAV 未启用");
        }
    }
    let auth = headers
        .get("Authorization")
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.len() <= 2048)
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Basic"))
        .and_then(|(_, v)| base64::engine::general_purpose::STANDARD.decode(v).ok())
        .and_then(|v| String::from_utf8(v).ok());
    // A client's initial Basic challenge is not a failed password attempt.
    let user = if let Some(auth) = auth {
        let permit = app.auth_slots.clone().acquire_owned().await?;
        let a = app.clone();
        Some(
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let (username, password) = auth.split_once(':').unwrap_or(("", ""));
                let check = {
                    let s = a.store.lock().unwrap();
                    crate::security::PasswordCheck::prepare(&s, &source, username, password)?
                };
                check.verify(&a)
            })
            .await?,
        )
    } else {
        None
    };
    let u = match user {
        Some(Ok(u)) => u,
        Some(Err(e)) if !e.to_string().starts_with("401:") => return Err(e),
        _ => {
            return Ok(Response::builder()
                .status(401)
                .header(
                    "WWW-Authenticate",
                    "Basic realm=\"HomeNAS\", charset=\"UTF-8\"",
                )
                .body(Body::empty())?);
        }
    };
    if method == "OPTIONS" {
        return Ok(Response::builder()
            .header("DAV", "1")
            .header(
                "Allow",
                "OPTIONS, PROPFIND, GET, HEAD, PUT, MKCOL, DELETE, MOVE, COPY",
            )
            .body(Body::empty())?);
    }
    if method == "PROPFIND" {
        let uri = req.uri().path().to_owned();
        return tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let s = app.read()?;
            propfind(&s, &u, &path, &uri, &headers)
        })
        .await?;
    }
    let (id, rel, p) = {
        let s = app.store.lock().unwrap();
        if !matches!(method.as_str(), "GET" | "HEAD") && s.config.dav_read_only {
            bail!("403:WebDAV 为只读");
        }
        locate(
            &s,
            &u,
            &path,
            !matches!(method.as_str(), "GET" | "HEAD" | "DELETE" | "COPY"),
            matches!(method.as_str(), "DELETE" | "MOVE"),
        )?
    };
    if matches!(method.as_str(), "GET" | "HEAD") {
        return crate::http::file(p, false, &headers, method == "HEAD", Some(guard)).await;
    }
    if rel.is_empty() {
        bail!("403:不能修改共享根目录");
    }
    if method == "PUT" {
        let temp = crate::http::TempFile(
            p.with_file_name(format!(".homenas-upload-{}", uuid::Uuid::new_v4())),
        );
        crate::http::stage_body(req.into_body(), &temp.0, 2 * 1024 * 1024 * 1024).await?;
        return tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let s = app.read()?;
            if !s.config.dav_enabled || s.config.dav_read_only {
                bail!("403:WebDAV 已停用或为只读");
            }
            let root = store::permission(&s, &u, id, true, p.exists())?;
            let dest = paths::resolve(&s, &root, &rel, true)?;
            let existed = dest.exists();
            paths::commit(&s, &temp.0, &dest, true)?;
            app.index.notify_one();
            Ok(if existed {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::CREATED
            }
            .into_response())
        })
        .await?;
    }
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        mutate(&app, &u, &method, &path, &headers)
    })
    .await?
}
fn mutate(app: &App, u: &User, method: &str, path: &str, headers: &HeaderMap) -> Result<Response> {
    let s = app.read()?;
    if !s.config.dav_enabled || s.config.dav_read_only {
        bail!("403:WebDAV 已停用或为只读");
    }
    let (id, rel, p) = locate(
        &s,
        u,
        path,
        !matches!(method, "DELETE" | "COPY"),
        matches!(method, "DELETE" | "MOVE"),
    )?;
    let mut status = StatusCode::CREATED;
    match method {
        "MKCOL" => fs::create_dir(&p)?,
        "DELETE" => {
            status = StatusCode::NO_CONTENT;
            crate::recycle::put(&s, u, id, &rel)?;
        }
        "MOVE" | "COPY" => {
            let (_, target_rel, target) = destination(&s, &u, &headers)?;
            if target_rel.is_empty() || paths::within(&target, &p) || paths::within(&p, &target) {
                bail!("403:源和目标不能重叠");
            }
            let replace = headers.get("Overwrite").is_none_or(|v| v != "F");
            if target.exists() {
                if !replace {
                    bail!("412:目标已存在");
                }
                status = StatusCode::NO_CONTENT;
            }
            if !target.parent().is_some_and(|p| p.is_dir()) {
                bail!("409:目标父目录不存在");
            }
            let depth = headers
                .get("Depth")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("infinity");
            if depth != "infinity" && !(method == "COPY" && depth == "0") {
                bail!("400:目录 Depth 必须为 infinity，COPY 也可使用 0");
            }
            if p.is_dir() {
                let temp = TempTree(
                    target.with_file_name(format!(".homenas-copy-{}", uuid::Uuid::new_v4())),
                );
                fs::create_dir(&temp.0)?;
                if depth != "0" {
                    for entry in walkdir::WalkDir::new(&p).follow_links(false).min_depth(1) {
                        if app.shutdown.is_cancelled() {
                            bail!("503:服务正在退出");
                        }
                        let entry = entry?;
                        if paths::reparse(entry.path())? {
                            bail!("403:不能复制链接或重解析点");
                        }
                        let suffix = entry.path().strip_prefix(&p)?;
                        let source_path = format!(
                            "/webdav/{id}/{}/{}",
                            rel.trim_end_matches('/'),
                            suffix.to_string_lossy().replace('\\', "/")
                        );
                        let _ = locate(&s, &u, &source_path, false, method == "MOVE")?;
                        let dest = temp.0.join(suffix);
                        if entry.file_type().is_dir() {
                            fs::create_dir(dest)?;
                        } else {
                            fs::copy(entry.path(), &dest)?;
                            fs::OpenOptions::new().write(true).open(dest)?.sync_all()?;
                        }
                    }
                }
                let current = app.read()?;
                if !current.config.dav_enabled
                    || current.config.dav_read_only
                    || current.instance != s.instance
                    || paths::protected_paths(&current) != paths::protected_paths(&s)
                    || locate(&current, u, path, method == "MOVE", method == "MOVE")?.2 != p
                    || destination(&current, u, headers)?.2 != target
                {
                    bail!("409:目录或权限已变更，请重试");
                }
                paths::commit(&current, &temp.0, &target, replace)?;
                if method == "MOVE" {
                    crate::recycle::put(&current, u, id, &rel)?;
                }
                app.index.notify_one();
                return Ok(status.into_response());
            }
            let temp = crate::http::TempFile(
                target.with_file_name(format!(".homenas-copy-{}", uuid::Uuid::new_v4())),
            );
            fs::copy(&p, &temp.0)?;
            fs::OpenOptions::new()
                .write(true)
                .open(&temp.0)?
                .sync_all()?;
            let current = app.read()?;
            if !current.config.dav_enabled
                || current.config.dav_read_only
                || current.instance != s.instance
                || paths::protected_paths(&current) != paths::protected_paths(&s)
                || locate(&current, u, path, method == "MOVE", method == "MOVE")?.2 != p
                || destination(&current, u, headers)?.2 != target
            {
                bail!("409:目录或权限已变更，请重试");
            }
            paths::commit(&current, &temp.0, &target, replace)?;
            if method == "MOVE" {
                crate::recycle::put(&current, u, id, &rel)?;
            }
        }
        _ => return Ok(StatusCode::METHOD_NOT_ALLOWED.into_response()),
    };
    app.index.notify_one();
    Ok(status.into_response())
}
struct TempTree(PathBuf);
impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn propfind(s: &Store, u: &User, path: &str, uri: &str, headers: &HeaderMap) -> Result<Response> {
    let depth = headers
        .get("Depth")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("1");
    if !matches!(depth, "0" | "1") {
        bail!("403:仅支持 Depth 0 或 1");
    }
    let mut out =
        String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><d:multistatus xmlns:d=\"DAV:\">");
    if path.trim_end_matches('/') == "/webdav" {
        out.push_str(&prop("/webdav/", "HomeNAS", None)?);
        if depth == "1" {
            for r in store::roots(&s, &u)? {
                out.push_str(&prop(
                    &format!("/webdav/{}/", r["id"]),
                    r["name"].as_str().unwrap_or(""),
                    None,
                )?);
            }
        }
    } else {
        let (_, rel, p) = locate(&s, &u, &path, false, false)?;
        out.push_str(&prop(
            uri,
            p.file_name().unwrap_or_default().to_string_lossy().as_ref(),
            Some(&p),
        )?);
        if depth == "1" && p.is_dir() {
            for e in fs::read_dir(&p)? {
                let e = e?;
                let n = e.file_name().to_string_lossy().into_owned();
                let child = if rel.is_empty() {
                    n.clone()
                } else {
                    format!("{rel}/{n}")
                };
                let id = path
                    .trim_start_matches("/webdav/")
                    .split('/')
                    .next()
                    .unwrap();
                if locate(&s, &u, &format!("/webdav/{id}/{child}"), false, false).is_ok() {
                    let encoded = percent_encoding::utf8_percent_encode(
                        &n,
                        percent_encoding::NON_ALPHANUMERIC,
                    );
                    out.push_str(&prop(
                        &format!("{}/{encoded}", uri.trim_end_matches('/')),
                        &n,
                        Some(&e.path()),
                    )?);
                }
            }
        }
    }
    out.push_str("</d:multistatus>");
    Ok(Response::builder()
        .status(207)
        .header("Content-Type", "application/xml; charset=utf-8")
        .body(Body::from(out))?)
}
