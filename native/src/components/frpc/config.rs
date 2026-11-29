//! Validate user configuration and restrict forwarding to the isolated web listener.
use crate::api::{num, strv};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::{fs, io::Read, path::PathBuf};

pub(super) fn managed_frpc_server_config(c: &Value) -> Result<String> {
    if strv(c, "serverAddr").is_empty() {
        bail!("请输入 FRP 服务器地址");
    }
    let quote = |v: &str| serde_json::to_string(v).unwrap();
    let mut tls = String::from("transport.tls.enable = true\n");
    let ca_file = strv(c, "trustedCaFile");
    if !ca_file.is_empty() {
        let ca = PathBuf::from(ca_file);
        if !ca.is_absolute() || !ca.is_file() {
            bail!("CA 证书路径无效，请填写 NAS 主机上已有证书文件的绝对路径；未配置 CA 时可留空");
        }
        tls.push_str(&format!(
            "transport.tls.trustedCaFile = {}\n",
            quote(ca_file)
        ));
    }
    let server_name = if strv(c, "serverName").is_empty() {
        strv(c, "serverAddr")
    } else {
        strv(c, "serverName")
    };
    tls.push_str(&format!(
        "transport.tls.serverName = {}\n",
        quote(server_name)
    ));
    Ok(format!(
        "serverAddr = {}\nserverPort = {}\nauth.method = \"token\"\nauth.token = {}\n{}",
        quote(strv(c, "serverAddr")),
        num(c, "serverPort", 7000),
        quote(strv(c, "token")),
        tls,
    ))
}

pub(super) fn managed_frpc_config(c: &Value, local_port: u16) -> Result<String> {
    if !(1..=65535).contains(&num(c, "remotePort", 0)) {
        bail!("FRP 映射端口须为 1–65535");
    }
    Ok(format!(
        "{}[[proxies]]\nname = {}\ntype = \"tcp\"\nlocalIP = \"127.0.0.1\"\nlocalPort = {}\nremotePort = {}\n",
        managed_frpc_server_config(c)?,
        serde_json::to_string(strv(c, "proxyName"))?,
        local_port,
        num(c, "remotePort", 0)
    ))
}

pub(super) fn read_external_frpc(path: &std::path::Path) -> Result<String> {
    if !path.is_absolute() || !path.is_file() {
        bail!("FRP 配置须为已有文件的绝对路径");
    }
    let mut text = String::new();
    fs::File::open(path)?
        .take(1024 * 1024 + 1)
        .read_to_string(&mut text)?;
    if text.len() > 1024 * 1024 {
        bail!("FRP 配置文件过大");
    }
    Ok(text)
}
pub(super) fn external_frpc_config(text: &str, web_port: u16, tunnel_port: u16) -> Result<String> {
    let mut c: toml::Value =
        toml::from_str(text).map_err(|_| anyhow::anyhow!("现有配置必须为有效的 FRP TOML 配置"))?;
    fn keys(v: &toml::Value, allowed: &[&str]) -> Result<()> {
        let table = v.as_table().context("FRP 配置结构无效")?;
        if table.keys().any(|key| !allowed.contains(&key.as_str())) {
            bail!("FRP 配置包含未获允许的选项；仅支持映射 HomeNAS 网页的 TCP 代理");
        }
        Ok(())
    }
    keys(
        &c,
        &[
            "serverAddr",
            "serverPort",
            "user",
            "auth",
            "transport",
            "log",
            "loginFailExit",
            "proxies",
        ],
    )?;
    if let Some(transport) = c.get("transport") {
        keys(
            transport,
            &[
                "protocol",
                "dialServerTimeout",
                "dialServerKeepalive",
                "poolCount",
                "tcpMux",
                "tcpMuxKeepaliveInterval",
                "heartbeatInterval",
                "heartbeatTimeout",
                "tls",
            ],
        )?;
        if let Some(tls) = transport.get("tls") {
            keys(
                tls,
                &[
                    "enable",
                    "certFile",
                    "keyFile",
                    "trustedCaFile",
                    "serverName",
                    "disableCustomTLSFirstByte",
                ],
            )?;
        }
    }
    let proxies = c
        .get_mut("proxies")
        .and_then(|v| v.as_array_mut())
        .context("FRP 配置须包含网页代理")?;
    if proxies.is_empty() || proxies.len() > 16 {
        bail!("FRP 代理数量须为 1–16");
    }
    for proxy in proxies {
        keys(
            proxy,
            &[
                "name",
                "type",
                "localIP",
                "localPort",
                "remotePort",
                "transport",
            ],
        )?;
        if proxy.get("type").and_then(|v| v.as_str()) != Some("tcp")
            || proxy
                .get("localIP")
                .and_then(|v| v.as_str())
                .unwrap_or("127.0.0.1")
                != "127.0.0.1"
            || proxy.get("localPort").and_then(|v| v.as_integer()) != Some(web_port.into())
            || !proxy
                .get("remotePort")
                .and_then(|v| v.as_integer())
                .is_some_and(|v| (1..=65535).contains(&v))
        {
            bail!("FRP 仅允许映射本机 HomeNAS 网页端口，禁止映射 WebDAV 或其他服务");
        }
        if let Some(transport) = proxy.get("transport") {
            keys(
                transport,
                &[
                    "useEncryption",
                    "useCompression",
                    "bandwidthLimit",
                    "bandwidthLimitMode",
                ],
            )?;
        }
        let table = proxy.as_table_mut().context("FRP 代理结构无效")?;
        table.insert("localIP".into(), toml::Value::String("127.0.0.1".into()));
        table.insert("localPort".into(), toml::Value::Integer(tunnel_port.into()));
    }
    let transport = c
        .as_table_mut()
        .unwrap()
        .entry("transport")
        .or_insert(toml::Value::Table(Default::default()));
    let tls = transport
        .as_table_mut()
        .context("FRP transport 无效")?
        .entry("tls")
        .or_insert(toml::Value::Table(Default::default()));
    tls.as_table_mut()
        .context("FRP TLS 无效")?
        .insert("enable".into(), toml::Value::Boolean(true));
    Ok(toml::to_string(&c)?)
}
