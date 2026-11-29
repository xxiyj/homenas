#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod activity;
mod api;
mod archive;
mod backup;
mod bookmarks;
mod cloud;
mod components;
mod dav;
mod http;
mod inference;
mod notes;
mod ocr;
mod paths;
mod people_ai;
mod photos;
mod platform;
mod recycle;
mod security;
mod shares;
mod storage_analysis;
mod store;
#[cfg(test)]
mod test_support;
mod uploads;
use anyhow::{Context, Result, bail};
fn main() {
    if let Err(e) = run() {
        tracing::error!("{e:#}");
        if !std::env::args().any(|a| a == "--headless") {
            platform::message(&format!("HomeNAS 无法启动\n\n{e:#}"));
        } else {
            eprintln!("{e:#}");
        }
        std::process::exit(1);
    }
}
fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let value = |key: &str| {
        args.iter()
            .position(|a| a == key)
            .and_then(|i| args.get(i + 1))
    };
    if let Some(i) = args.iter().position(|a| a == "--ai-server") {
        if args.len() != i + 3 {
            bail!("AI server 参数无效");
        }
        return components::ai_server(
            std::path::Path::new(&args[i + 1]),
            std::path::Path::new(&args[i + 2]),
        );
    }
    if let Some(i) = args.iter().position(|a| a == "--ai-worker") {
        if args.len() != i + 5 {
            bail!("AI worker 参数无效");
        }
        let result = inference::run(
            std::path::Path::new(&args[i + 1]),
            std::path::Path::new(&args[i + 2]),
            &serde_json::from_str(&args[i + 3])?,
        );
        let output = match result {
            Ok(v) => serde_json::json!({"result":v}),
            Err(e) => serde_json::json!({"error":format!("{e:#}")}),
        };
        return store::atomic_write(
            std::path::Path::new(&args[i + 4]),
            &serde_json::to_vec(&output)?,
        );
    }
    if let Some(p) = value("--firewall") {
        return platform::firewall_helper(p.parse()?);
    }
    let headless = args.iter().any(|a| a == "--headless");
    let testing = args.iter().any(|a| a == "--test-mode");
    if testing && (!headless || value("--data-dir").is_none()) {
        bail!("--test-mode 需要 --headless 和独立 --data-dir");
    }
    let base = if let Some(p) = value("--data-dir") {
        std::path::PathBuf::from(p)
    } else {
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").context("缺少 LOCALAPPDATA")?)
            .join("HomeNAS-Rust")
    };
    std::fs::create_dir_all(&base)?;
    let base = std::fs::canonicalize(base)?;
    let background = args.iter().any(|a| a == "--background");
    let Some(_instance) = platform::instance(&base, background || headless)? else {
        return Ok(());
    };
    std::fs::create_dir_all(base.join("logs"))?;
    let (writer, _log_guard) = tracing_appender::non_blocking(tracing_appender::rolling::daily(
        base.join("logs"),
        "homenas.log",
    ));
    let _ = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(writer)
        .with_env_filter("info")
        .try_init();
    let app = store::App::open(
        base,
        testing,
        value("--port").map(|s| s.parse()).transpose()?,
    )?;
    {
        let mut s = app.store.lock().unwrap();
        let host = if s.config.lan && store::has_owner(&s) {
            "0.0.0.0"
        } else {
            "127.0.0.1"
        };
        if std::net::TcpListener::bind((host, s.config.port)).is_err() {
            let next = (4174..65535)
                .find(|p| std::net::TcpListener::bind((host, *p)).is_ok())
                .context("没有可用端口")?;
            if headless || !platform::choose_port(s.config.port, next) {
                bail!("端口 {} 被占用；使用 --port 指定空闲端口", s.config.port);
            }
            s.config.port = next;
            app.save(&s.config)?;
        }
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let a = app.clone();
    let server = runtime.spawn(async move {
        let result = http::serve(a.clone()).await;
        if let Err(ref e) = result {
            tracing::error!("监听服务停止: {e:#}");
            a.shutdown.cancel();
        }
        result
    });
    let index = runtime.spawn(photos::index_loop(app.clone()));
    let ai = runtime.spawn(photos::ai_loop(app.clone()));
    let thumbs = runtime.spawn(photos::thumbnail_loop(app.clone()));
    let relay = runtime.spawn(components::supervise(app.clone()));
    let maintenance = runtime.spawn(activity::maintenance(app.clone()));
    let a = app.clone();
    runtime.spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        a.shutdown.cancel();
    });
    if headless {
        runtime.block_on(app.shutdown.cancelled());
    } else {
        if !background {
            let a = app.clone();
            runtime.spawn(async move {
                for _ in 0..100 {
                    let port = a.store.lock().unwrap().config.port;
                    if tokio::net::TcpStream::connect(("127.0.0.1", port))
                        .await
                        .is_ok()
                    {
                        platform::open(&platform::url(&a));
                        break;
                    }
                    if a.shutdown.is_cancelled() {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            });
        }
        if let Err(e) = platform::tray(app.clone()) {
            app.shutdown.cancel();
            return Err(e);
        }
    }
    app.shutdown.cancel();
    runtime.block_on(async {
        let _ = index.await;
        let _ = relay.await;
        let _ = ai.await;
        let _ = thumbs.await;
        let _ = maintenance.await;
        while app.work_busy.load(std::sync::atomic::Ordering::Acquire) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        server.await.context("监听线程退出")?
    })?;
    if let Some(mut child) = app.frpc.lock().unwrap().take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let s = app.store.lock().unwrap();
    s.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    s.notes.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    Ok(())
}
