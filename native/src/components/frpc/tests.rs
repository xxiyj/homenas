use super::probe::connection_failure;
use super::*;

#[test]
fn external_configs_only_forward_web_to_the_isolated_listener() {
    let base = "serverAddr = '127.0.0.1'\ntransport.tls.enable = false\n[[proxies]]\nname = 'web'\ntype = 'tcp'\nlocalIP = '127.0.0.1'\nlocalPort = 4173\nremotePort = 7417\n";
    let safe: toml::Value =
        toml::from_str(&external_frpc_config(base, 4173, 51234).unwrap()).unwrap();
    assert_eq!(safe["proxies"][0]["localPort"].as_integer(), Some(51234));
    assert_eq!(safe["transport"]["tls"]["enable"].as_bool(), Some(true));
    for unsafe_text in [
        base.replace("localPort = 4173", "localPort = 5005"),
        base.replace("127.0.0.1'\nlocalPort", "192.168.1.10'\nlocalPort"),
        base.replace("type = 'tcp'", "type = 'http'"),
        format!("includes = ['other.toml']\n{base}"),
        format!("webServer.port = 7400\n{base}"),
        format!("{base}\n[proxies.plugin]\ntype = 'static_file'\nlocalPath = 'C:/'"),
        format!("{base}\n[[visitors]]\nname = 'bypass'"),
        base.replace("remotePort = 7417", "remotePort = 0"),
    ] {
        assert!(external_frpc_config(&unsafe_text, 4173, 51234).is_err());
    }
    let multiple = format!(
        "{base}\n[[proxies]]\nname='second'\ntype='tcp'\nlocalPort=4173\nremotePort=7418\n"
    );
    let safe: toml::Value =
        toml::from_str(&external_frpc_config(&multiple, 4173, 51234).unwrap()).unwrap();
    assert!(
        safe["proxies"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["localPort"].as_integer() == Some(51234))
    );
}

#[test]
fn optional_ca_keeps_tls_and_omits_empty_trust_file() {
    for ca in [Value::Null, json!("")] {
        let config = managed_frpc_config(
            &json!({"serverAddr":"nas.example.com","trustedCaFile":ca,"remotePort":7417}),
            4174,
        )
        .unwrap();
        assert!(config.contains("transport.tls.enable = true\n"));
        assert!(!config.contains("trustedCaFile"));
        assert!(config.contains("transport.tls.serverName = \"nas.example.com\"\n"));
        assert!(config.contains("localPort = 4174\nremotePort = 7417\n"));
    }
}

#[test]
fn supplied_ca_and_server_name_are_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let ca = dir.path().join("CA 证书.pem");
    fs::write(&ca, b"test certificate path").unwrap();
    let config = managed_frpc_config(
        &json!({"serverAddr":"192.0.2.1","trustedCaFile":ca,"serverName":"nas.example.com","remotePort":7417}),
        4173,
    )
    .unwrap();
    assert!(config.contains(&format!(
        "transport.tls.trustedCaFile = {}\n",
        serde_json::to_string(&ca).unwrap()
    )));
    assert!(config.contains("transport.tls.serverName = \"nas.example.com\"\n"));
}

#[test]
fn supplied_ca_requires_an_existing_absolute_file() {
    let dir = tempfile::tempdir().unwrap();
    for ca in [
        PathBuf::from("relative-ca.pem"),
        dir.path().join("missing.pem"),
        dir.path().to_path_buf(),
    ] {
        let error = managed_frpc_config(
            &json!({"serverAddr":"nas.example.com","trustedCaFile":ca,"remotePort":7417}),
            4173,
        )
        .unwrap_err();
        assert!(error.to_string().contains("CA 证书路径无效"));
    }
}

#[test]
fn server_probe_has_auth_and_tls_without_registering_proxies() {
    let config = managed_frpc_server_config(&json!({
        "serverAddr":"nas.example.com","token":"test-token",
        "proxyName":"existing-proxy","remotePort":7417
    }))
    .unwrap();
    assert!(config.contains("auth.token = \"test-token\"\n"));
    assert!(config.contains("transport.tls.enable = true\n"));
    assert!(!config.contains("[[proxies]]"));
    assert!(!config.contains("existing-proxy"));
    assert!(!config.contains("remotePort"));
}

#[test]
fn server_probe_errors_are_actionable_without_echoing_secrets() {
    for (log, expected) in [
        (
            "login to server failed: token secret doesn't match",
            "token",
        ),
        (
            "login to server failed: x509: certificate is not valid",
            "证书",
        ),
        (
            "login to server failed: dial tcp: lookup bad.example: no such host",
            "DNS",
        ),
        ("login to server failed: connection refused", "拒绝连接"),
        ("login to server failed: i/o timeout", "超时"),
        ("failed with secret", "服务器连接失败"),
    ] {
        let message = connection_failure(log);
        assert!(message.contains(expected));
        assert!(!message.contains("secret"));
    }
}
