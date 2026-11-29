//! FRPC control API, managed process lifecycle and restart supervision.
mod config;
mod probe;
#[cfg(test)]
mod tests;

use super::directory;
use crate::{
    api::{Reply, num, ok, strv},
    store::{self, App, Store},
};
use anyhow::{Context, Result, bail};
use config::{
    external_frpc_config, managed_frpc_config, managed_frpc_server_config, read_external_frpc,
};
pub use probe::FrpcConnectionTest;
use serde_json::{Value, json};
use std::{fs, io::Read, path::PathBuf, sync::Arc, time::Duration};

pub fn frpc(
    app: &Arc<App>,
    s: &mut Store,
    m: &str,
    p: &[&str],
    b: &Value,
    local: bool,
) -> Result<Reply> {
    let mut c = store::setting(
        s,
        "frpc",
        json!({"enabled":false,"mode":"managed","serverPort":7000,"localPort":s.config.port,"proxyName":"homenas"}),
    );
    let mut action = p.get(1).copied().unwrap_or("");
    if !matches!(
        action,
        "" | "start" | "stop" | "restart" | "verify" | "test-connection"
    ) {
        bail!("404:FRP 操作不存在");
    }
    if (!action.is_empty() && m != "POST") || (action.is_empty() && !matches!(m, "GET" | "PUT")) {
        bail!("405:FRP 操作的请求方法无效");
    }
    let verifying = action == "verify";
    let testing = action == "test-connection";
    // Check both the incoming fields and the saved configuration before any write
    // or process action. A remote caller cannot run a previously selected program.
    if !local && m != "GET" && action != "stop" {
        for key in ["binaryPath", "configPath", "trustedCaFile"] {
            if !strv(b, key).is_empty() || !strv(&c, key).is_empty() {
                bail!("403:自定义 FRP 程序、配置或证书路径只能在 NAS 本机操作");
            }
        }
        if strv(b, "mode") == "external" || strv(&c, "mode") == "external" {
            bail!("403:现有 FRP 配置文件只能在 NAS 本机操作");
        }
    }
    if (testing || verifying) && m != "POST" {
        bail!("405:请使用 POST 执行连接测试或配置校验");
    }
    if m == "PUT" || verifying || testing {
        for k in [
            "enabled",
            "mode",
            "serverAddr",
            "serverPort",
            "proxyName",
            "localPort",
            "remotePort",
            "publicUrl",
            "binaryPath",
            "configPath",
            "trustedCaFile",
            "serverName",
        ] {
            if !b[k].is_null() {
                c[k] = b[k].clone();
            }
        }
        if b["token"].as_str().is_some_and(|v| !v.is_empty()) {
            c["token"] = b["token"].clone();
        }
        let url = strv(&c, "publicUrl");
        if !url.is_empty() {
            let url = url::Url::parse(url)?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
                || url.path() != "/"
            {
                bail!("公开地址须为不含账号、路径或查询参数的 HTTPS 地址");
            }
        }
        if !matches!(strv(&c, "mode"), "managed" | "external") {
            bail!("FRP 模式无效");
        }
        for key in ["serverPort", "localPort"] {
            if !(1..=65535).contains(&num(&c, key, 0)) {
                bail!("FRP 端口无效");
            }
        }
        if strv(&c, "mode") == "managed" && num(&c, "localPort", 0) != s.config.port as i64 {
            bail!("FRP 仅允许映射 HomeNAS 网页端口，禁止映射 WebDAV 或其他服务");
        }
        if strv(&c, "mode") == "managed" && (c["enabled"] == true || verifying) && !testing {
            managed_frpc_config(&c, s.config.port)?;
        }
        if strv(&c, "mode") == "external" && (c["enabled"] == true || verifying) {
            let path = PathBuf::from(strv(&c, "configPath"));
            if !path.is_absolute() {
                bail!("FRP 配置路径须为绝对路径");
            }
            external_frpc_config(&read_external_frpc(&path)?, s.config.port, s.config.port)?;
        }
        if !verifying && !testing {
            store::set_setting(s, "frpc", &c)?;
            app.frpc_paused
                .store(false, std::sync::atomic::Ordering::Relaxed);
            action = if c["enabled"] == true {
                "restart"
            } else {
                "stop"
            };
        }
    }
    let binary = if strv(&c, "binaryPath").is_empty() {
        directory(s).join("frpc.exe")
    } else {
        PathBuf::from(strv(&c, "binaryPath"))
    };
    if testing {
        if strv(&c, "mode") != "managed" {
            bail!("连接测试适用于表单生成配置；现有配置文件请保存并启动后查看连接日志");
        }
        if !binary.is_absolute() || !binary.is_file() {
            bail!("FRP 客户端不可用，请先下载组件或检查程序路径");
        }
        let config = format!(
            "{}loginFailExit = true\nlog.to = \"console\"\nlog.level = \"info\"\nlog.disablePrintColor = true\ntransport.dialServerTimeout = 8\ntransport.dialServerKeepalive = 8\n",
            managed_frpc_server_config(&c)?
        );
        return Ok(Reply::FrpcConnectionTest(FrpcConnectionTest {
            binary,
            directory: directory(s),
            config,
        }));
    }
    // Validate and capture the complete safe configuration before stopping a live tunnel.
    let prepared = if matches!(action, "start" | "restart" | "verify") && binary.is_file() {
        if !binary.is_absolute() {
            bail!("客户端路径必须为绝对路径");
        }
        let port = app.tunnel_port.load(std::sync::atomic::Ordering::Acquire);
        if port == 0 {
            bail!("外网安全入口尚未就绪");
        }
        Some(if strv(&c, "mode") == "external" {
            external_frpc_config(
                &read_external_frpc(&PathBuf::from(strv(&c, "configPath")))?,
                s.config.port,
                port,
            )?
        } else {
            if num(&c, "localPort", s.config.port.into()) != s.config.port as i64 {
                bail!("FRP 仅允许映射 HomeNAS 网页端口，禁止映射 WebDAV 或其他服务");
            }
            managed_frpc_config(&c, port)?
        })
    } else {
        None
    };
    if matches!(action, "stop" | "restart") {
        if let Some(mut child) = app.frpc.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    if action == "stop" {
        app.frpc_paused
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if matches!(action, "start" | "restart") {
        app.frpc_paused
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }
    if matches!(action, "start" | "restart" | "verify") {
        if !binary.is_file() {
            *app.frpc_error.lock().unwrap() = Some("FRP 客户端未安装，请先下载组件".into());
            if m != "PUT" {
                bail!("FRP 客户端未安装，请先下载组件");
            }
            action = "";
        }
    }
    if matches!(action, "start" | "restart" | "verify") {
        if !binary.is_absolute() {
            bail!("客户端路径必须为绝对路径");
        }
        let config = {
            let text = prepared.context("FRP 安全配置尚未就绪")?;
            let config = directory(s).join(if verifying {
                format!("verify-{}.toml", uuid::Uuid::new_v4())
            } else {
                "frpc.toml".into()
            });
            fs::create_dir_all(config.parent().unwrap())?;
            store::atomic_write_secure(&config, text.as_bytes())?;
            config
        };
        if !config.is_absolute() || !config.is_file() {
            bail!("FRP 配置路径无效");
        }
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new(&binary);
        cmd.creation_flags(0x08000000);
        if action == "verify" {
            let _temporary = crate::http::TempFile(config.clone());
            let output = directory(s).join(format!("verify-{}.log", uuid::Uuid::new_v4()));
            let _cleanup = crate::http::TempFile(output.clone());
            store::atomic_write_secure(&output, b"")?;
            let log = fs::OpenOptions::new().write(true).open(&output)?;
            let mut child = cmd
                .args(["verify", "-c"])
                .arg(&config)
                .stdin(std::process::Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log)
                .spawn()
                .context("无法启动 FRP 客户端，请检查文件是否缺失或被系统阻止")?;
            let start = std::time::Instant::now();
            loop {
                if let Some(exit) = child.try_wait()? {
                    if !exit.success() {
                        let mut bytes = vec![];
                        fs::File::open(&output)?
                            .take(65536)
                            .read_to_end(&mut bytes)?;
                        bail!("FRP 配置校验失败：{}", String::from_utf8_lossy(&bytes));
                    }
                    break;
                }
                if app.shutdown.is_cancelled() || start.elapsed() > Duration::from_secs(10) {
                    let _ = child.kill();
                    let _ = child.wait();
                    bail!("FRP 配置校验中止或超时");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            return ok(json!({"ok":true}));
        }
        let mut process = app.frpc.lock().unwrap();
        if process.is_some() {
            bail!("409:FRP 已在运行");
        }
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(app.base.join("logs/frpc.log"))?;
        *process = Some(
            cmd.arg("-c")
                .arg(config)
                .stdout(log.try_clone()?)
                .stderr(log)
                .spawn()
                .context("无法启动 FRP 客户端，请检查文件是否缺失或被系统阻止")?,
        );
        *app.frpc_error.lock().unwrap() = None;
    }
    let mut process = app.frpc.lock().unwrap();
    let mut error = app.frpc_error.lock().unwrap().clone();
    if let Some(child) = process.as_mut() {
        if let Some(status) = child.try_wait()? {
            error = Some(format!("FRP 已退出：{status}"));
            *app.frpc_error.lock().unwrap() = error.clone();
            *process = None;
        }
    }
    c.as_object_mut().unwrap().remove("token");
    c["hasToken"] = json!(!strv(&store::setting(s, "frpc", json!({})), "token").is_empty());
    c["binaryPath"] = json!(binary);
    c["installed"] = json!(binary.is_file());
    c["status"] = json!(if process.is_some() {
        "running"
    } else if error.is_some() {
        "error"
    } else {
        "stopped"
    });
    c["lastError"] = json!(error);
    c["pid"] = json!(process.as_ref().map(|p| p.id()));
    let logs = (|| -> std::io::Result<String> {
        use std::io::{Seek, SeekFrom};
        let mut file = fs::File::open(app.base.join("logs/frpc.log"))?;
        let offset = file.metadata()?.len().saturating_sub(65536);
        file.seek(SeekFrom::Start(offset))?;
        let mut data = vec![];
        file.read_to_end(&mut data)?;
        Ok(String::from_utf8_lossy(&data).into_owned())
    })()
    .unwrap_or_default();
    c["logs"] = json!(
        logs.lines()
            .rev()
            .take(100)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|v| json!({"message":v,"level":"info"}))
            .collect::<Vec<_>>()
    );
    ok(c)
}
pub async fn supervise(app: Arc<App>) {
    loop {
        let a = app.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _guard = a.gate.blocking_read();
            let mut s = a.store.lock().unwrap();
            let enabled = store::setting(&s, "frpc", json!({}))["enabled"] == true;
            if enabled && !a.frpc_paused.load(std::sync::atomic::Ordering::Relaxed) {
                let running = a
                    .frpc
                    .lock()
                    .unwrap()
                    .as_mut()
                    .is_some_and(|p| p.try_wait().ok() == Some(None));
                if !running {
                    a.frpc.lock().unwrap().take();
                    if let Err(e) = frpc(&a, &mut s, "POST", &["frpc", "start"], &json!({}), true) {
                        *a.frpc_error.lock().unwrap() = Some(e.to_string());
                    }
                }
            }
        })
        .await;
        tokio::select! { _=app.shutdown.cancelled()=>break, _=tokio::time::sleep(Duration::from_secs(10))=>{} }
    }
}
