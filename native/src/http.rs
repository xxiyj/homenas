use crate::{
    api::{ContextData, Reply},
    paths,
    store::App,
};
use anyhow::{Context, Result, bail};
use axum::{
    Extension, Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Multipart, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::any,
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
#[cfg(test)]
mod tests;
mod transport;
#[derive(rust_embed::RustEmbed)]
#[folder = "../public/"]
pub struct Assets;
#[derive(Clone, Copy)]
pub struct Tunnel(pub bool);
pub fn router(app: Arc<App>, dav_only: bool) -> Router {
    scoped_router(app, dav_only, false)
}
fn scoped_router(app: Arc<App>, dav_only: bool, tunnel: bool) -> Router {
    let router = if dav_only {
        Router::new()
            .route("/webdav", any(handler))
            .route("/webdav/", any(handler))
            .route("/webdav/{*path}", any(handler))
            .fallback(|| async { StatusCode::NOT_FOUND })
            .with_state(app)
            .layer(Extension(Tunnel(tunnel)))
            .layer(DefaultBodyLimit::disable())
    } else {
        Router::new()
            .fallback(handler)
            .with_state(app)
            .layer(Extension(Tunnel(tunnel)))
            .layer(DefaultBodyLimit::disable())
    };
    router.layer(tower_http::compression::CompressionLayer::new())
}
pub async fn serve(app: Arc<App>) -> Result<()> {
    let mut listeners: Vec<((SocketAddr, bool), tokio_util::sync::CancellationToken)> = vec![];
    let mut tasks = vec![];
    // FRPC uses a separate listener; a loopback transport never grants local rights.
    let tunnel = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    app.tunnel_port.store(
        tunnel.local_addr()?.port(),
        std::sync::atomic::Ordering::Release,
    );
    let routes = scoped_router(app.clone(), false, true);
    let stop = app.shutdown.clone();
    let tunnel_task = tokio::spawn(async move {
        transport::serve(tunnel, routes, stop).await;
    });
    let mut first = true;
    loop {
        let c = { app.store.lock().unwrap().config.clone() };
        let host = if c.lan && crate::store::has_owner(&app.store.lock().unwrap()) {
            std::net::Ipv4Addr::UNSPECIFIED
        } else {
            std::net::Ipv4Addr::LOCALHOST
        };
        let desired: Vec<_> = std::iter::once((c.port, false))
            .chain(if c.dav_enabled && c.dav_port != c.port {
                Some((c.dav_port, true))
            } else {
                None
            })
            .map(|(port, dav)| (SocketAddr::from((host, port)), dav))
            .collect();
        // WebDAV settings must not interrupt the webpage or its reverse proxy connections.
        listeners.retain(|(key, stop)| {
            if desired.contains(key) {
                true
            } else {
                stop.cancel();
                false
            }
        });
        for (addr, dav) in desired {
            if listeners.iter().any(|(key, _)| *key == (addr, dav)) {
                continue;
            }
            let port = addr.port();
            let mut bound = tokio::net::TcpListener::bind((host, port)).await;
            if !first {
                for _ in 0..40 {
                    if bound.is_ok() || app.shutdown.is_cancelled() {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    bound = tokio::net::TcpListener::bind((host, port)).await;
                }
            }
            let listener = match bound {
                Ok(l) => l,
                Err(e) => {
                    tracing::error!("端口 {port} 监听失败: {e}");
                    if !dav {
                        return Err(anyhow::anyhow!("端口 {port} 监听失败：{e}"));
                    }
                    continue;
                }
            };
            let stop = tokio_util::sync::CancellationToken::new();
            let signal = stop.clone();
            let routes = router(app.clone(), dav);
            listeners.push(((addr, dav), stop));
            tasks.push(tokio::spawn(async move {
                transport::serve(listener, routes, signal).await;
            }));
            tracing::info!(
                "{} http://{host}:{port}",
                if dav { "WebDAV" } else { "HomeNAS" }
            );
        }
        first = false;
        tasks.retain(|task| !task.is_finished());
        tokio::select! {_=app.shutdown.cancelled()=>break,_=app.rebind.notified()=>{}}
    }
    for (_, stop) in listeners {
        stop.cancel();
    }
    tasks.push(tunnel_task);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
    for mut task in tasks {
        if tokio::time::timeout_at(deadline, &mut task).await.is_err() {
            task.abort();
            let _ = task.await;
        }
    }
    Ok(())
}
pub async fn handler(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Extension(Tunnel(tunnel)): Extension<Tunnel>,
    req: Request,
) -> Response {
    let result = handle(app, peer, tunnel, req).await;
    let mut response = match result {
        Ok(r) => r,
        Err(e) => error(e),
    };
    let headers = response.headers_mut();
    headers.insert("X-Content-Type-Options", "nosniff".parse().unwrap());
    headers.insert("X-Frame-Options", "DENY".parse().unwrap());
    if !headers.contains_key("Referrer-Policy") {
        headers.insert("Referrer-Policy", "same-origin".parse().unwrap());
    }
    if !headers.contains_key("Content-Security-Policy") {
        headers.insert(
            "Content-Security-Policy",
            "sandbox; default-src 'none'; base-uri 'none'; frame-ancestors 'none'"
                .parse()
                .unwrap(),
        );
    }
    if !headers.contains_key("Cache-Control") {
        headers.insert("Cache-Control", "no-store".parse().unwrap());
    }
    response
}
pub fn error(e: anyhow::Error) -> Response {
    let text = e.to_string();
    let (code, msg) = text
        .split_once(':')
        .and_then(|(c, m)| {
            c.parse::<u16>()
                .ok()
                .filter(|c| {
                    [
                        400, 401, 403, 404, 405, 409, 412, 413, 416, 423, 429, 500, 503,
                    ]
                    .contains(c)
                })
                .map(|c| (c, m))
        })
        .unwrap_or_else(|| {
            if e.chain()
                .any(|cause| cause.is::<rusqlite::Error>() || cause.is::<std::io::Error>())
            {
                (500, "服务器处理失败，请查看本机日志")
            } else {
                (400, text.as_str())
            }
        });
    tracing::warn!("HTTP {code}: {e:#}");
    let mut response = (
        StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST),
        axum::Json(json!({"error":msg})),
    )
        .into_response();
    if code == 429 {
        let retry_after = e
            .downcast_ref::<crate::security::LoginThrottle>()
            .map_or(900, |throttle| throttle.retry_after);
        response
            .headers_mut()
            .insert("Retry-After", retry_after.to_string().parse().unwrap());
    }
    response
}
async fn handle(app: Arc<App>, peer: SocketAddr, tunnel: bool, req: Request) -> Result<Response> {
    let method = req.method().to_string();
    let raw = req.uri().path().to_owned();
    let path = percent_encoding::percent_decode_str(&raw)
        .decode_utf8()?
        .into_owned();
    let q: Value = json!(
        url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
            .into_owned()
            .collect::<std::collections::HashMap<_, _>>()
    );
    let headers = req.headers().clone();
    let local = crate::security::local_request(peer.ip(), &headers, tunnel);
    if !matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") {
        if let Some(origin) = headers.get("Origin").and_then(|v| v.to_str().ok()) {
            let host = headers
                .get("Host")
                .and_then(|v| v.to_str().ok())
                .context("缺少 Host")?;
            let origin = url::Url::parse(origin)?;
            if origin.host_str().is_none() || origin.authority() != host {
                bail!("403:跨站请求已拒绝");
            }
        }
        if headers
            .get("Sec-Fetch-Site")
            .is_some_and(|v| v == "cross-site")
        {
            bail!("403:跨站请求已拒绝");
        }
    }
    if app.shutdown.is_cancelled() {
        bail!("503:服务正在退出");
    }
    if path == "/webdav" || path.starts_with("/webdav/") {
        if !crate::security::allow_dav(peer.ip(), &headers, tunnel) {
            bail!("403:WebDAV 仅允许通过局域网 IP 直接访问，外网域名与隧道访问已禁用");
        }
        let _guard = app.gate.clone().read_owned().await;
        return crate::dav::handle(
            app.clone(),
            req,
            path,
            q,
            headers,
            if local {
                "local".into()
            } else {
                format!("dav:{}", peer.ip())
            },
            _guard,
        )
        .await;
    }
    let migration = (path == "/api/settings/locations" || path == "/api/settings/notes")
        && method == "PUT"
        || (path == "/api/setup/storage/select" && method == "POST");
    // Reject unauthorized exclusive operations before waiting for active transfers.
    if migration {
        let s = app.store.lock().unwrap();
        if path == "/api/setup/storage/select" {
            if !local || crate::store::has_owner(&s) {
                bail!("403:仅允许本机首次设置");
            }
        } else {
            let cookie = headers
                .get("Cookie")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            crate::store::authenticate(&s, cookie)
                .map_err(|_| anyhow::anyhow!("401:请先登录"))?
                .owner()?;
        }
    }
    let write_guard = if migration {
        Some(
            tokio::time::timeout(
                std::time::Duration::from_secs(30),
                app.gate.clone().write_owned(),
            )
            .await
            .map_err(|_| anyhow::anyhow!("409:仍有传输进行中，请完成后重试"))?,
        )
    } else {
        None
    };
    let read_guard = if !migration {
        Some(app.gate.clone().read_owned().await)
    } else {
        None
    };
    let write_guard = write_guard;
    let cookie = headers
        .get("Cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let parts = path.trim_matches('/').split('/').collect::<Vec<_>>();
    if method == "PUT" && parts.len() == 3 && parts[0] == "api" && parts[1] == "uploads" {
        let bytes = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            axum::body::to_bytes(req.into_body(), 2 * 1024 * 1024),
        )
        .await
        .map_err(|_| anyhow::anyhow!("400:数据块读取超时"))?
        .map_err(|_| anyhow::anyhow!("413:数据块过大或不完整"))?;
        let id = parts[2].to_string();
        let offset = crate::api::strv(&q, "offset")
            .parse::<u64>()
            .context("上传偏移不合法")?;
        let verify = crate::api::strv(&q, "verify") == "true";
        let result = tokio::task::spawn_blocking(move || {
            let _guard = read_guard;
            let s = app.store.lock().unwrap();
            let u = crate::store::authenticate(&s, &cookie)
                .map_err(|_| anyhow::anyhow!("401:请先登录"))?;
            crate::uploads::chunk(&s, &u, &id, offset, verify, &bytes)
        })
        .await??;
        return Ok(axum::Json(result).into_response());
    }
    if method == "POST"
        && ((parts.get(1) == Some(&"files") && parts.get(3) == Some(&"upload"))
            || (parts.get(1) == Some(&"notes")
                && matches!(parts.get(3), Some(&"images") | Some(&"attachments"))))
    {
        return multipart(app, req, &parts, &q, &cookie, read_guard).await;
    }
    if method == "GET"
        && parts.get(1) == Some(&"notes")
        && matches!(parts.get(3), Some(&"images") | Some(&"attachments"))
        && parts.len() == 5
    {
        let a = app.clone();
        let cookie = cookie.clone();
        let note = parts[2].to_owned();
        let item = parts[4].to_owned();
        let item_kind = parts[3].to_owned();
        let read_kind = item_kind.clone();
        let (mime, name, bytes) = tokio::task::spawn_blocking(move || {
            let _guard = read_guard;
            let s = a.read()?;
            let u = crate::store::authenticate(&s, &cookie)
                .map_err(|_| anyhow::anyhow!("401:请先登录"))?;
            if read_kind == "images" {
                let (mime, bytes) = crate::notes::image_read(&s, &u, &note, &item)?;
                Ok((mime, format!("image-{}", item), bytes))
            } else {
                crate::notes::attachment_read(&s, &u, &note, &item)
            }
        })
        .await??;
        let download_name = if item_kind == "attachments" || q["download"].as_str() == Some("1") {
            let extension = match mime.as_str() {
                "image/jpeg" => "jpg",
                "image/png" => "png",
                "image/webp" => "webp",
                _ => "bin",
            };
            let filename = if item_kind == "attachments" {
                name
            } else {
                format!("{}.{}", name, extension)
            };
            let encoded = percent_encoding::utf8_percent_encode(
                &filename,
                percent_encoding::NON_ALPHANUMERIC,
            );
            Some(format!("attachment; filename*=UTF-8''{}", encoded))
        } else {
            None
        };
        return Ok(Response::builder()
            .header("Content-Type", mime)
            .header(
                "Content-Disposition",
                download_name.unwrap_or_else(|| "inline".to_owned()),
            )
            .body(Body::from(bytes))?);
    }
    if !path.starts_with("/api/") && !path.starts_with("/share/") {
        if method != "GET" && method != "HEAD" {
            bail!("404:资源不存在");
        }
        let name = if path == "/" {
            "index.html"
        } else {
            path.trim_start_matches('/')
        };
        let file = Assets::get(name).context("404:资源不存在")?;
        let etag = format!("\"{}\"", crate::store::hash(&file.data));
        let unchanged = headers
            .get("If-None-Match")
            .is_some_and(|v| v == etag.as_str());
        return Ok(Response::builder().status(if unchanged {304}else{200}).header("ETag",etag).header("Cache-Control","public, no-cache").header("Content-Type",mime_guess::from_path(name).first_or_octet_stream().as_ref()).header("Content-Security-Policy","default-src 'self'; img-src 'self' data: blob: https://webrd01.is.autonavi.com https://webrd02.is.autonavi.com https://webrd03.is.autonavi.com https://webrd04.is.autonavi.com; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'").body(if method=="HEAD" || unchanged{Body::empty()}else{Body::from(file.data.into_owned())})?);
    }
    let origin = format!(
        "http://{}",
        headers
            .get("Host")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("127.0.0.1:4173")
    );
    let password_request = matches!(path.as_str(), "/api/auth/login" | "/api/auth/password");
    let body_limit = if password_request {
        16 * 1024
    } else {
        3 * 1024 * 1024
    };
    let bytes = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        axum::body::to_bytes(req.into_body(), body_limit),
    )
    .await
    .map_err(|_| anyhow::anyhow!("400:请求内容读取超时"))?
    .map_err(|_| anyhow::anyhow!("413:请求内容过大或不完整"))?;
    let auth_permit = if password_request {
        Some(app.auth_slots.clone().acquire_owned().await?)
    } else {
        None
    };
    let body = if bytes.is_empty() {
        json!({})
    } else if path.starts_with("/share/")
        && headers.get("Content-Type").is_some_and(|v| {
            v.to_str()
                .unwrap_or("")
                .starts_with("application/x-www-form-urlencoded")
        })
    {
        json!(
            url::form_urlencoded::parse(&bytes)
                .into_owned()
                .collect::<std::collections::HashMap<_, _>>()
        )
    } else {
        serde_json::from_slice(&bytes).context("JSON 请求格式错误")?
    };
    let image_version = q.get("v").and_then(Value::as_str).map(str::to_owned);
    let context = ContextData {
        method: method.clone(),
        path,
        query: q,
        body,
        cookie: cookie.clone(),
        local,
        origin,
        source: if local {
            "local".into()
        } else if tunnel {
            format!("tunnel:{}", peer.ip())
        } else {
            format!("remote:{}", peer.ip())
        },
    };
    let a = app.clone();
    let (reply, read_guard, _write_guard) = tokio::task::spawn_blocking(move || {
        let _permit = auth_permit;
        let guards = (read_guard, write_guard);
        let reply = {
            let read_only = matches!(context.method.as_str(), "GET" | "HEAD")
                && matches!(
                    context.path.split('/').nth(2),
                    Some(
                        "photos"
                            | "albums"
                            | "people"
                            | "photo-faces"
                            | "smart-albums"
                            | "photo-ai"
                            | "notes"
                            | "files"
                            | "system"
                            | "storage"
                    )
                );
            if read_only {
                let mut store = a.read()?;
                crate::api::dispatch(&a, &mut store, context)?
            } else {
                let mut store = a.store.lock().unwrap();
                crate::api::dispatch(&a, &mut store, context)?
            }
        };
        let reply = if let Reply::PasswordCheck(check, new_password) = reply {
            crate::api::finish_password(&a, check, new_password)?
        } else if let Reply::Archive(job) = reply {
            job.run(&a)?
        } else if let Reply::UploadCommit(job) = reply {
            job.run(&a)?
        } else if let Reply::FileOperation(job) = reply {
            job.run(&a)?
        } else {
            reply
        };
        Ok::<_, anyhow::Error>((reply, guards.0, guards.1))
    })
    .await??;
    let reply = if let Reply::FrpcConnectionTest(probe) = reply {
        let a = app.clone();
        let guard = read_guard;
        let reply = tokio::task::spawn_blocking(move || {
            let _guard = guard;
            probe.run(&a)
        })
        .await??;
        if let Reply::Json(status, value, _) = reply {
            return Ok((StatusCode::from_u16(status)?, axum::Json(value)).into_response());
        }
        bail!("服务器连接测试返回格式错误");
    } else {
        reply
    };
    match reply {
        Reply::PasswordCheck(..) => unreachable!(),
        Reply::FileOperation(_) => unreachable!(),
        Reply::UploadCommit(_) => unreachable!(),
        Reply::Archive(_) => unreachable!(),
        Reply::Download(file, name) => {
            let len = file.metadata()?.len();
            drop(read_guard);
            Ok(Response::builder()
                .header("Content-Type", "application/zip")
                .header("Content-Length", len)
                .header(
                    "Content-Disposition",
                    format!(
                        "attachment; filename=\"HomeNAS.zip\"; filename*=UTF-8''{}",
                        percent_encoding::utf8_percent_encode(
                            &name,
                            percent_encoding::NON_ALPHANUMERIC
                        )
                    ),
                )
                .body(if method == "HEAD" {
                    Body::empty()
                } else {
                    Body::from_stream(tokio_util::io::ReaderStream::new(
                        tokio::fs::File::from_std(file),
                    ))
                })?)
        }
        Reply::CloudDownload(url, access_token, name) => {
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::custom(|attempt| {
                    if attempt.previous().len() >= 5 || attempt.url().scheme() != "https" {
                        attempt.stop()
                    } else {
                        attempt.follow()
                    }
                }))
                .timeout(std::time::Duration::from_secs(300))
                .build()?;
            let mut request = client.get(&url).header(
                "Cookie",
                format!("x_pan_client_id=third_party_agent; x_pan_access_token={access_token}"),
            );
            if let Some(range) = headers.get("Range") {
                request = request.header(reqwest::header::RANGE, range);
            }
            let upstream = request
                .send()
                .await
                .map_err(|error| anyhow::anyhow!("夸克下载失败：{}", error.without_url()))?;
            let status = upstream.status();
            if !status.is_success() && status != StatusCode::PARTIAL_CONTENT {
                bail!("夸克下载失败（HTTP {status}）");
            }
            let mut response = Response::builder()
                .status(status)
                .header("Content-Type", "application/octet-stream")
                .header(
                    "Content-Disposition",
                    format!(
                        "attachment; filename=\"download\"; filename*=UTF-8''{}",
                        percent_encoding::utf8_percent_encode(
                            &name,
                            percent_encoding::NON_ALPHANUMERIC
                        )
                    ),
                )
                .header("Accept-Ranges", "bytes");
            for header in [
                reqwest::header::CONTENT_LENGTH,
                reqwest::header::CONTENT_RANGE,
            ] {
                if let Some(value) = upstream.headers().get(&header) {
                    response = response.header(header, value);
                }
            }
            let stream = upstream.bytes_stream();
            Ok(response.body(if method == "HEAD" {
                Body::empty()
            } else {
                Body::from_stream(stream)
            })?)
        }
        Reply::FrpcConnectionTest(_) => unreachable!(),
        Reply::ShareForm(wrong) => {
            let message = if wrong {
                "提取码不正确，请重新输入。"
            } else {
                "输入分享者提供的提取码下载文件。"
            };
            Ok(Response::builder().header("Content-Type","text/html; charset=utf-8").header("Content-Security-Policy","default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'").header("Referrer-Policy","no-referrer").body(Body::from(format!("<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>HomeNAS 分享</title><style>body{{font:16px system-ui;background:#f5f6fa;padding:10vh 20px}}main{{max-width:380px;margin:auto;padding:32px;background:white;border-radius:20px}}input,button{{box-sizing:border-box;width:100%;padding:12px;margin-top:16px}}button{{cursor:pointer}}</style><main><h1>HomeNAS 分享</h1><p>{message}</p><form method=\"post\"><label>提取码<input name=\"code\" type=\"password\" required maxlength=\"64\" autocomplete=\"off\"></label><button type=\"submit\">下载</button></form></main></html>")))?)
        }
        Reply::Json(status, v, cookie) => {
            let mut r = (StatusCode::from_u16(status)?, axum::Json(v)).into_response();
            if let Some(token) = cookie {
                r.headers_mut().insert(
                    "Set-Cookie",
                    format!(
                        "homenas_rust={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}",
                        if token.is_empty() { 0 } else { 604800 }
                    )
                    .parse()?,
                );
            }
            Ok(r)
        }
        Reply::File(path, download) => {
            file(path, download, &headers, method == "HEAD", read_guard).await
        }
        Reply::Thumbnail(job) => {
            if !job.cached.exists() {
                static DECODERS: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> =
                    std::sync::OnceLock::new();
                let permit = DECODERS
                    .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(4)))
                    .clone()
                    .acquire_owned()
                    .await?;
                let (generated, read_guard) = tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    // Keep migration blocked even if the HTTP client disconnects.
                    let gate = read_guard;
                    job.generate()?;
                    Ok::<_, anyhow::Error>((job, gate))
                })
                .await??;
                return thumbnail_response(
                    &app,
                    generated,
                    image_version.as_deref(),
                    &cookie,
                    &headers,
                    method == "HEAD",
                    read_guard,
                )
                .await;
            }
            thumbnail_response(
                &app,
                job,
                image_version.as_deref(),
                &cookie,
                &headers,
                method == "HEAD",
                read_guard,
            )
            .await
        }
    }
}
async fn thumbnail_response(
    app: &App,
    job: crate::photos::Thumbnail,
    requested_version: Option<&str>,
    cookie: &str,
    headers: &HeaderMap,
    head: bool,
    guard: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
) -> Result<Response> {
    {
        let s = app.read()?;
        let u =
            crate::store::authenticate(&s, cookie).map_err(|_| anyhow::anyhow!("401:请先登录"))?;
        crate::photos::cached_access(&s, &u, job.id, &job.rel)?;
    }
    let version_matches =
        requested_version.is_some() && requested_version == job.browser_version.as_deref();
    let mut response = file(job.cached, false, headers, head, guard).await?;
    // Stable source versions can stay in this browser's private cache. Requests
    // that reach the server still authenticate before file/ETag handling.
    response.headers_mut().insert(
        "Cache-Control",
        if version_matches {
            "private, max-age=31536000, immutable"
        } else {
            "private, no-cache"
        }
        .parse()?,
    );
    response.headers_mut().insert("Vary", "Cookie".parse()?);
    Ok(response)
}
pub async fn file(
    path: PathBuf,
    download: bool,
    headers: &HeaderMap,
    head: bool,
    guard: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
) -> Result<Response> {
    let mut f = tokio::fs::File::open(&path)
        .await
        .context("404:文件不存在")?;
    let meta = f.metadata().await?;
    if !meta.is_file() {
        bail!("404:不是文件");
    }
    // The opened handle remains valid; a download need not block profile relocation.
    drop(guard);
    let size = meta.len();
    let etag = format!(
        "\"{}\"",
        crate::store::hash(format!("{}:{size}:{:?}", path.display(), meta.modified()?))
    );
    if headers
        .get("If-None-Match")
        .is_some_and(|v| v == etag.as_str())
    {
        return Ok(Response::builder()
            .status(304)
            .header("ETag", etag)
            .body(Body::empty())?);
    }
    let mut start = 0;
    let mut end = size.saturating_sub(1);
    let mut status = 200;
    if let Some(range) = headers
        .get("Range")
        .and_then(|v| v.to_str().ok())
        .filter(|_| headers.get("If-Range").is_none_or(|x| x == etag.as_str()))
    {
        let Some((a, b)) = range.strip_prefix("bytes=").and_then(|r| r.split_once('-')) else {
            bail!("416:无效的 Range 请求");
        };
        if b.contains(',') || size == 0 {
            bail!("416:不支持多区间 Range");
        }
        if a.is_empty() {
            let suffix = b.parse::<u64>()?;
            if suffix == 0 {
                bail!("416:无效的 Range");
            }
            start = size.saturating_sub(suffix);
        } else {
            start = a.parse()?;
            if !b.is_empty() {
                end = b.parse::<u64>()?.min(end);
            }
            if start > end || start >= size {
                let r = Response::builder()
                    .status(416)
                    .header("Content-Range", format!("bytes */{size}"))
                    .body(Body::empty())?;
                return Ok(r);
            }
        }
        status = 206;
    }
    let len = if size == 0 { 0 } else { end - start + 1 };
    f.seek(std::io::SeekFrom::Start(start)).await?;
    let mut response = Response::builder()
        .status(status)
        .header(
            "Content-Type",
            mime_guess::from_path(&path)
                .first_or_octet_stream()
                .as_ref(),
        )
        .header("Content-Length", len)
        .header("Accept-Ranges", "bytes")
        .header("ETag", etag);
    if status == 206 {
        response = response.header("Content-Range", format!("bytes {start}-{end}/{size}"));
    }
    if download {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        response = response.header(
            "Content-Disposition",
            format!(
                "attachment; filename=\"download\"; filename*=UTF-8''{}",
                percent_encoding::utf8_percent_encode(&name, percent_encoding::NON_ALPHANUMERIC)
            ),
        );
    }
    let body = if head {
        Body::empty()
    } else {
        let reader = tokio_util::io::ReaderStream::new(f.take(len));
        Body::from_stream(reader)
    };
    Ok(response.body(body)?)
}
pub struct TempFile(pub PathBuf);
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
async fn multipart(
    app: Arc<App>,
    req: Request,
    p: &[&str],
    q: &Value,
    cookie: &str,
    guard: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
) -> Result<Response> {
    let u = {
        let s = app.store.lock().unwrap();
        crate::store::authenticate(&s, cookie).map_err(|_| anyhow::anyhow!("401:请先登录"))?
    };
    let notes = p[1] == "notes";
    let note_attachments = notes && p[3] == "attachments";
    let id = if notes { 0 } else { p[2].parse::<i64>()? };
    let rel = crate::api::strv(q, "path").to_owned();
    let stage = if notes {
        None
    } else {
        let s = app.store.lock().unwrap();
        let root = crate::store::permission(&s, &u, id, true, false)?;
        let folder = paths::resolve(&s, &root, &rel, false)?;
        if !folder.is_dir() {
            bail!("上传目录不存在");
        }
        Some(TempFile(
            folder.join(format!(".homenas-upload-{}", uuid::Uuid::new_v4())),
        ))
    };
    let mut multipart = Multipart::from_request(req, &()).await?;
    let mut count = 0;
    let mut filename = String::new();
    let mut field_mime = String::new();
    let mut image = vec![];
    while let Some(mut field) = multipart.next_field().await? {
        let name = field.name().unwrap_or("").to_owned();
        if name
            == if notes {
                if note_attachments {
                    "attachment"
                } else {
                    "image"
                }
            } else {
                "file"
            }
        {
            count += 1;
            if count > 1 {
                bail!("每个请求只允许上传一个文件");
            }
            filename = field.file_name().context("文件名缺失")?.to_owned();
            field_mime = field
                .content_type()
                .unwrap_or("application/octet-stream")
                .to_owned();
            paths::name(&filename)?;
            let mut size = 0u64;
            let mut target = if let Some(ref temp) = stage {
                Some(
                    tokio::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&temp.0)
                        .await?,
                )
            } else {
                None
            };
            while let Some(bytes) = field.chunk().await? {
                size += bytes.len() as u64;
                if size
                    > if notes {
                        100 * 1024 * 1024
                    } else {
                        2 * 1024 * 1024 * 1024
                    }
                {
                    bail!("413:文件超过上传限制");
                }
                if app.shutdown.is_cancelled() {
                    bail!("503:上传已中止");
                }
                if let Some(ref mut file) = target {
                    file.write_all(&bytes).await?;
                } else {
                    image.extend_from_slice(&bytes);
                }
            }
            if let Some(file) = target {
                file.sync_all().await?;
            }
        } else {
            let bytes = field.bytes().await?;
            if bytes.len() > 4096 {
                bail!("上传字段过长");
            }
            if name == "path" && !bytes.is_empty() && bytes.as_ref() != rel.as_bytes() {
                bail!("请通过 URL 指定上传目录");
            }
        }
    }
    if count != 1 {
        bail!("缺少上传文件");
    }
    let a = app.clone();
    let note = p[2].to_owned();
    let v = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let s = a.store.lock().unwrap();
        if notes {
            crate::store::user_by_id(&s, u.id)?;
            if note_attachments {
                crate::notes::attachment_upload(&s, &u, &note, &filename, &field_mime, &image)
            } else {
                crate::notes::image_upload(&s, &u, &note, &image)
            }
        } else {
            let root = crate::store::permission(&s, &u, id, true, false)?;
            let parent = paths::resolve(&s, &root, &rel, false)?;
            let temp = stage.as_ref().unwrap();
            if temp.0.parent() != Some(parent.as_path()) || paths::reparse(&parent)? {
                bail!("上传目录已变更");
            }
            let dest = paths::unique(&parent.join(filename));
            if paths::protected(&s, &dest, true) {
                bail!("目标为保护路径");
            }
            paths::commit(&s, &temp.0, &dest, false)?;
            a.index.notify_one();
            Ok(json!({"ok":true,"name":dest.file_name().unwrap_or_default().to_string_lossy()}))
        }
    })
    .await??;
    Ok((StatusCode::CREATED, axum::Json(v)).into_response())
}
pub async fn stage_body(body: Body, path: &Path, limit: u64) -> Result<u64> {
    let mut file = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .await?;
    let mut stream = body.into_data_stream();
    let mut size = 0;
    while let Some(chunk) = stream.next().await {
        let chunk: Bytes = chunk?;
        size += chunk.len() as u64;
        if size > limit {
            bail!("413:文件超过上传限制");
        }
        file.write_all(&chunk).await?;
    }
    file.sync_all().await?;
    Ok(size)
}
