//! Bounded, serialized authentication probes that never register a proxy.
use crate::{
    api::{Reply, ok},
    store::{self, App},
};
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::{fs, io::Read, path::PathBuf, time::Duration};

pub struct FrpcConnectionTest {
    pub(super) binary: PathBuf,
    pub(super) directory: PathBuf,
    pub(super) config: String,
}

pub(super) fn connection_failure(log: &str) -> &'static str {
    let log = log.to_lowercase();
    if log.contains("token") || log.contains("authentication") || log.contains("authorization") {
        "服务器认证失败，请核对 token 是否与 FRPS 一致"
    } else if log.contains("x509") || log.contains("certificate") || log.contains("tls:") {
        "TLS 握手或证书验证失败，请检查服务器 TLS 设置、CA 证书和 TLS 名称"
    } else if log.contains("no such host") || log.contains("lookup ") || log.contains("getaddrinfo")
    {
        "无法解析服务器地址，请检查域名和 DNS"
    } else if log.contains("refused") {
        "服务器拒绝连接，请检查 FRPS 是否运行及服务器端口是否正确"
    } else if log.contains("timeout") || log.contains("deadline exceeded") {
        "连接服务器超时，请检查地址、端口、防火墙和云服务器安全组"
    } else {
        "服务器连接失败，请检查 FRPS 配置、网络和客户端版本"
    }
}

impl FrpcConnectionTest {
    pub fn run(self, app: &App) -> Result<Reply> {
        // Keep a slow server from blocking other NAS requests or spawning many probes.
        static PROBE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _probe = PROBE
            .try_lock()
            .map_err(|_| anyhow::anyhow!("409:已有服务器连接测试正在进行，请稍后重试"))?;
        fs::create_dir_all(&self.directory)?;
        let id = uuid::Uuid::new_v4();
        let config = self.directory.join(format!("connection-test-{id}.toml"));
        let output = self.directory.join(format!("connection-test-{id}.log"));
        let _config_cleanup = crate::http::TempFile(config.clone());
        let _output_cleanup = crate::http::TempFile(output.clone());
        store::atomic_write_secure(&config, self.config.as_bytes())?;
        store::atomic_write_secure(&output, b"")?;
        let log = fs::OpenOptions::new().write(true).open(&output)?;
        use std::os::windows::process::CommandExt;
        let child = std::process::Command::new(&self.binary)
            .creation_flags(0x08000000)
            .arg("-c")
            .arg(&config)
            .stdin(std::process::Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()
            .context("无法启动 FRP 客户端，请检查文件是否缺失或被系统阻止")?;
        struct ProbeChild(std::process::Child);
        impl Drop for ProbeChild {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut child = ProbeChild(child);
        let start = std::time::Instant::now();
        loop {
            if app.shutdown.is_cancelled() {
                bail!("服务器连接测试已中止");
            }
            let exited = child.0.try_wait()?.is_some();
            let mut bytes = vec![];
            fs::File::open(&output)?
                .take(65536)
                .read_to_end(&mut bytes)?;
            let log = String::from_utf8_lossy(&bytes);
            if !exited && log.contains("login to server success") {
                return ok(
                    json!({"ok":true,"message":"服务器连接成功，TLS 握手及 token 认证通过。测试连接已断开；映射端口和外网 HTTPS 访问请在保存并应用后检查。"}),
                );
            }
            if exited || log.contains("login to server failed") {
                bail!("{}", connection_failure(&log));
            }
            if start.elapsed() > Duration::from_secs(15) {
                bail!("连接服务器超时，请检查地址、端口、防火墙和云服务器安全组");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
