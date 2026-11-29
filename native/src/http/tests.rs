use super::*;
use crate::test_support::Fixture;
use base64::Engine;

async fn request(
    f: &Fixture,
    peer: &str,
    tunnel: bool,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Response {
    let mut req = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    handler(
        State(f.app.clone()),
        ConnectInfo(peer.parse().unwrap()),
        Extension(Tunnel(tunnel)),
        req.body(Body::from(body.to_owned())).unwrap(),
    )
    .await
}

#[tokio::test]
async fn dav_enforces_network_boundary_before_basic_authentication() -> Result<()> {
    let f = Fixture::new()?;
    f.app.store.lock().unwrap().config.dav_enabled = true;
    let direct = [("Host", "127.0.0.1:4173")];
    let reply = request(
        &f,
        "127.0.0.1:1234",
        false,
        "OPTIONS",
        "/webdav/",
        &direct,
        "",
    )
    .await;
    assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
    assert!(reply.headers().contains_key("WWW-Authenticate"));
    for (peer, tunnel, headers) in [
        ("127.0.0.1:1234", true, direct.to_vec()),
        ("8.8.8.8:1234", false, direct.to_vec()),
        ("127.0.0.1:1234", false, vec![("Host", "nas.example.com")]),
        (
            "127.0.0.1:1234",
            false,
            vec![
                ("Host", "127.0.0.1:4173"),
                ("X-Forwarded-For", "192.168.1.20"),
            ],
        ),
        ("127.0.0.1:1234", false, vec![]),
    ] {
        let reply = request(&f, peer, tunnel, "OPTIONS", "/webdav/", &headers, "").await;
        assert_eq!(reply.status(), StatusCode::FORBIDDEN, "{peer} {headers:?}");
        assert!(!reply.headers().contains_key("WWW-Authenticate"));
    }
    Ok(())
}

#[tokio::test]
async fn dav_decodes_request_paths_once_and_rejects_encoded_escape_sequences() -> Result<()> {
    let f = Fixture::new()?;
    f.app.store.lock().unwrap().config.dav_enabled = true;
    std::fs::write(f.root.join("照片 a.txt"), b"unicode")?;
    std::fs::write(f.root.join("%2e%2e"), b"literal")?;
    let auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode("owner:fixture-password")
    );
    let headers = [("Host", "127.0.0.1:4173"), ("Authorization", auth.as_str())];
    for (path, expected) in [
        ("/webdav/1/%E7%85%A7%E7%89%87%20a.txt", "unicode"),
        ("/webdav/1/%252e%252e", "literal"),
    ] {
        let reply = request(&f, "127.0.0.1:1234", false, "GET", path, &headers, "").await;
        assert_eq!(reply.status(), StatusCode::OK);
        assert_eq!(
            axum::body::to_bytes(reply.into_body(), 128).await?,
            expected
        );
    }
    for path in [
        "/webdav/1/%2e%2e/outside",
        "/webdav/1/a%2f..%2f..%2foutside",
        "/webdav/1/%5coutside",
        "/webdav/1/a%3astream",
        "/webdav/1/a%00b",
        "/webdav/1/%FF",
    ] {
        let reply = request(
            &f,
            "127.0.0.1:1234",
            false,
            "PUT",
            path,
            &headers,
            "changed",
        )
        .await;
        assert!(
            matches!(reply.status().as_u16(), 400 | 403),
            "{path}: {}",
            reply.status()
        );
    }
    assert_eq!(std::fs::read(f.root.join("readme.txt"))?, b"original");
    Ok(())
}

#[tokio::test]
async fn setup_cannot_gain_local_privileges_through_loopback_proxy_or_tunnel() -> Result<()> {
    let f = Fixture::new()?;
    f.app
        .store
        .lock()
        .unwrap()
        .db
        .execute("DELETE FROM users", [])?;
    let direct = [("Host", "127.0.0.1:4173")];
    for (peer, tunnel, headers) in [
        ("192.168.1.20:1234", false, direct.to_vec()),
        ("127.0.0.1:1234", true, direct.to_vec()),
        ("127.0.0.1:1234", false, vec![("Host", "nas.example.com")]),
        (
            "127.0.0.1:1234",
            false,
            vec![("Host", "127.0.0.1:4173"), ("Forwarded", "for=127.0.0.1")],
        ),
    ] {
        let reply = request(&f, peer, tunnel, "POST", "/api/setup", &headers, "{}").await;
        assert_eq!(reply.status(), StatusCode::FORBIDDEN);
    }
    // Local requests reach credential validation; remote requests never do.
    let reply = request(
        &f,
        "127.0.0.1:1234",
        false,
        "POST",
        "/api/setup",
        &direct,
        "{}",
    )
    .await;
    assert_eq!(reply.status(), StatusCode::BAD_REQUEST);
    assert!(!crate::store::has_owner(&f.app.store.lock().unwrap()));
    Ok(())
}

#[tokio::test]
async fn cross_site_mutations_are_rejected_before_writing_files() -> Result<()> {
    let f = Fixture::new()?;
    f.app.store.lock().unwrap().config.dav_enabled = true;
    for headers in [
        vec![
            ("Host", "127.0.0.1:4173"),
            ("Origin", "https://outside.example"),
        ],
        vec![("Host", "127.0.0.1:4173"), ("Sec-Fetch-Site", "cross-site")],
    ] {
        let reply = request(
            &f,
            "127.0.0.1:1234",
            false,
            "PUT",
            "/webdav/1/readme.txt",
            &headers,
            "changed",
        )
        .await;
        assert_eq!(reply.status(), StatusCode::FORBIDDEN);
        assert_eq!(reply.headers()["X-Content-Type-Options"], "nosniff");
        assert_eq!(reply.headers()["X-Frame-Options"], "DENY");
    }
    assert_eq!(std::fs::read(f.root.join("readme.txt"))?, b"original");
    Ok(())
}

#[tokio::test]
async fn uploaded_html_is_sandboxed_and_static_assets_are_revalidated() -> Result<()> {
    let f = Fixture::new()?;
    f.app.store.lock().unwrap().config.dav_enabled = true;
    std::fs::write(
        f.root.join("untrusted.html"),
        b"<script>fetch('/api/users')</script>",
    )?;
    let auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode("owner:fixture-password")
    );
    let reply = request(
        &f,
        "127.0.0.1:1234",
        false,
        "GET",
        "/webdav/1/untrusted.html",
        &[("Host", "127.0.0.1:4173"), ("Authorization", &auth)],
        "",
    )
    .await;
    assert_eq!(reply.status(), StatusCode::OK);
    assert!(
        reply.headers()["Content-Security-Policy"]
            .to_str()?
            .starts_with("sandbox;")
    );
    let page = request(
        &f,
        "127.0.0.1:1234",
        false,
        "GET",
        "/",
        &[("Host", "127.0.0.1:4173")],
        "",
    )
    .await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()["Cache-Control"], "public, no-cache");
    assert!(
        page.headers()["Content-Security-Policy"]
            .to_str()?
            .contains("https://webrd01.is.autonavi.com")
    );
    assert!(
        !page.headers()["Content-Security-Policy"]
            .to_str()?
            .starts_with("sandbox;")
    );
    let etag = page.headers()["ETag"].to_str()?.to_owned();
    let cached = request(
        &f,
        "127.0.0.1:1234",
        false,
        "GET",
        "/",
        &[("Host", "127.0.0.1:4173"), ("If-None-Match", &etag)],
        "",
    )
    .await;
    assert_eq!(cached.status(), StatusCode::NOT_MODIFIED);
    let failure = error(
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "C:/private/secrets.sqlite",
        )
        .into(),
    );
    assert_eq!(failure.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = axum::body::to_bytes(failure.into_body(), 4096).await?;
    assert!(!String::from_utf8_lossy(&body).contains("secrets"));
    Ok(())
}
