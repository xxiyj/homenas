use super::*;
use crate::test_support::Fixture;

fn call(
    f: &Fixture,
    cookie: &str,
    method: &str,
    path: &str,
    body: Value,
    query: Value,
    local: bool,
) -> Result<Reply> {
    dispatch(
        &f.app,
        &mut f.app.store.lock().unwrap(),
        ContextData {
            method: method.into(),
            path: path.into(),
            body,
            query,
            cookie: cookie.into(),
            local,
            origin: "http://127.0.0.1:4173".into(),
            source: "127.0.0.1".into(),
        },
    )
}
fn json_reply(reply: Reply) -> Value {
    match reply {
        Reply::Json(_, value, _) => value,
        _ => panic!("expected JSON"),
    }
}

#[test]
fn file_sorting_search_pagination_and_health_respect_visible_roots() -> Result<()> {
    let f = Fixture::new()?;
    f.grant(false, false)?;
    let cookie = f.cookie(&f.member)?;
    for index in 0..205 {
        let name = format!("needle-{index:03}.txt");
        fs::write(f.root.join(&name), vec![b'x'; index])?;
        f.app.store.lock().unwrap().db.execute(
            "INSERT INTO file_names(root_id,relative_path,name,name_fold,type,size) VALUES(1,?1,?1,?1,'file',?2)",
            params![name, index as i64],
        )?;
    }
    let hidden = f.root.parent().unwrap().join("private");
    fs::create_dir(&hidden)?;
    {
        let s = f.app.store.lock().unwrap();
        s.db.execute(
            "INSERT INTO roots(id,name,path) VALUES(2,'private',?1)",
            [hidden.to_string_lossy().as_ref()],
        )?;
        s.db.execute("INSERT INTO file_names(root_id,relative_path,name,name_fold,type,size) VALUES(2,'needle-secret','needle-secret','needle-secret','file',99)", [])?;
    }
    let page = |page| -> Result<Value> {
        Ok(json_reply(call(
            &f,
            &cookie,
            "GET",
            "/api/files",
            json!({}),
            json!({"rootId":1,"sort":"size","direction":"desc","limit":2,"page":page}),
            false,
        )?))
    };
    assert_eq!(page(0)?["items"][0]["name"], "needle-204.txt");
    assert_eq!(page(1)?["items"][0]["name"], "needle-202.txt");
    let mut found = std::collections::HashSet::new();
    for offset in [0, 100, 200] {
        let value = json_reply(call(
            &f,
            &cookie,
            "GET",
            "/api/files/search",
            json!({}),
            json!({"q":"needle","offset":offset,"limit":100}),
            false,
        )?);
        assert_eq!(value["hasMore"], offset != 200);
        for item in value["items"].as_array().unwrap() {
            assert_eq!(item["rootId"], 1);
            assert!(found.insert(item["path"].as_str().unwrap().to_owned()));
        }
    }
    assert_eq!(found.len(), 205);
    let value = json_reply(call(
        &f,
        &cookie,
        "GET",
        "/api/system",
        json!({}),
        json!({}),
        false,
    )?);
    assert_eq!(value["roots"].as_array().unwrap().len(), 1);
    let health = &value["roots"][0]["health"];
    assert_eq!(health["online"], true);
    assert_eq!(health["indexedFiles"], 205);
    assert!(health["totalBytes"].as_u64().unwrap() > 0);
    assert!(health["availableBytes"].as_u64().unwrap() <= health["totalBytes"].as_u64().unwrap());
    assert!(!health["diskId"].as_str().unwrap().contains(':'));
    denied(
        call(
            &f,
            &cookie,
            "GET",
            "/api/system/diagnostics",
            json!({}),
            json!({}),
            false,
        ),
        "403:",
    );
    Ok(())
}

#[test]
fn file_listing_reports_recursive_visible_folder_sizes() -> Result<()> {
    let f = Fixture::new()?;
    let cookie = f.cookie(&f.owner)?;
    let nested = f.root.join("Documents").join("Nested");
    let unicode_nested = f.root.join("文档").join("子目录");
    fs::create_dir_all(&nested)?;
    fs::create_dir_all(&unicode_nested)?;
    fs::write(f.root.join("Documents/one.txt"), [0; 5])?;
    fs::write(nested.join("two.txt"), [0; 11])?;
    fs::write(unicode_nested.join("文件.txt"), [0; 7])?;
    fs::create_dir(f.root.join("Empty"))?;
    {
        let s = f.app.store.lock().unwrap();
        for (path, name, size) in [
            ("Documents/one.txt", "one.txt", 5),
            ("Documents/Nested/two.txt", "two.txt", 11),
            ("文档/子目录/文件.txt", "文件.txt", 7),
        ] {
            s.db.execute(
                "INSERT INTO file_names(root_id,relative_path,name,name_fold,type,size) VALUES(1,?1,?2,?3,'file',?4)",
                params![path, name, name.to_lowercase(), size],
            )?;
        }
    }

    let value = json_reply(call(
        &f,
        &cookie,
        "GET",
        "/api/files",
        json!({}),
        json!({"rootId":1,"path":"","limit":200}),
        false,
    )?);
    let items = value["items"].as_array().unwrap();
    let size = |name: &str| {
        items.iter().find(|item| item["name"] == name).unwrap()["size"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(size("Documents"), 16);
    assert_eq!(size("Empty"), 0);

    let value = json_reply(call(
        &f,
        &cookie,
        "GET",
        "/api/files",
        json!({}),
        json!({"rootId":1,"path":"文档","limit":200}),
        false,
    )?);
    assert_eq!(value["items"][0]["name"], "子目录");
    assert_eq!(value["items"][0]["size"], 7);
    Ok(())
}

fn denied(reply: Result<Reply>, prefix: &str) {
    match reply {
        Err(e) => assert!(e.to_string().starts_with(prefix), "{e:#}"),
        Ok(_) => panic!("authorization unexpectedly succeeded"),
    }
}

#[test]
fn web_file_copy_move_preserve_data_and_recheck_permissions() -> Result<()> {
    let f = Fixture::new()?;
    let cookie = f.cookie(&f.member)?;
    f.grant(true, false)?;
    let prepare =
        |action: &str, source: &str, target: &str| -> Result<file_operation::FileOperation> {
            match call(
                &f,
                &cookie,
                "POST",
                &format!("/api/files/1/{action}"),
                json!({"path":source,"targetRootId":1,"targetPath":target}),
                json!({}),
                true,
            )? {
                Reply::FileOperation(job) => Ok(job),
                _ => panic!("expected copy/move job"),
            }
        };
    assert!(prepare("move", "readme.txt", "moved.txt").is_err());
    let job = prepare("copy", "readme.txt", "copied.txt")?;
    f.grant(false, false)?;
    assert!(job.run(&f.app).is_err());
    assert!(!f.root.join("copied.txt").exists());
    f.grant(true, true)?;
    prepare("copy", "readme.txt", "copied.txt")?.run(&f.app)?;
    assert_eq!(fs::read(f.root.join("copied.txt"))?, b"original");
    assert!(prepare("copy", "readme.txt", "copied.txt").is_err());
    assert!(prepare("copy", "readme.txt", "../escape.txt").is_err());
    assert!(prepare("copy", "readme.txt", ".homenas-copy-bad").is_err());
    fs::create_dir(f.root.join("folder"))?;
    fs::write(f.root.join("folder/child.txt"), b"nested")?;
    assert!(prepare("copy", "folder", "folder/child").is_err());
    prepare("move", "folder", "moved")?.run(&f.app)?;
    assert!(!f.root.join("folder").exists());
    assert_eq!(fs::read(f.root.join("moved/child.txt"))?, b"nested");
    let recycle = json_reply(call(
        &f,
        &cookie,
        "GET",
        "/api/recycle",
        json!({}),
        json!({}),
        true,
    )?);
    let item = recycle["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["path"] == "folder")
        .unwrap();
    call(
        &f,
        &cookie,
        "POST",
        &format!("/api/recycle/{}/restore", item["id"].as_str().unwrap()),
        json!({"rootId":1}),
        json!({}),
        true,
    )?;
    assert_eq!(fs::read(f.root.join("folder/child.txt"))?, b"nested");
    Ok(())
}

#[test]
fn wrong_current_password_is_validation_error_but_wrong_login_is_unauthorized() -> Result<()> {
    for changing in [true, false] {
        let f = Fixture::new()?;
        let check = crate::security::PasswordCheck::prepare(
            &f.app.store.lock().unwrap(),
            "local",
            &f.member.username,
            "wrong-password",
        )?;
        denied(
            finish_password(
                &f.app,
                check,
                changing.then(|| "replacement-password".into()),
            ),
            if changing { "400:" } else { "401:" },
        );
    }
    Ok(())
}

#[test]
fn remote_owner_cannot_browse_host_add_roots_or_run_saved_custom_frpc() -> Result<()> {
    let f = Fixture::new()?;
    let cookie = f.cookie(&f.owner)?;
    for (method, path, body) in [
        ("GET", "/api/host/folders", json!({})),
        ("POST", "/api/roots", json!({"rootPath":f.root})),
        ("POST", "/api/roots", json!({"rootPaths":[f.root]})),
        (
            "PUT",
            "/api/settings/frpc",
            json!({"binaryPath":"C:/Windows/System32/cmd.exe"}),
        ),
        (
            "POST",
            "/api/settings/frpc/verify",
            json!({"configPath":"C:/secret.toml"}),
        ),
    ] {
        denied(
            call(&f, &cookie, method, path, body, json!({}), false),
            "403:",
        );
    }
    for setting in [
        json!({"binaryPath":"C:/Windows/System32/cmd.exe"}),
        json!({"configPath":"C:/secret.toml"}),
        json!({"trustedCaFile":"C:/secret.pem"}),
        json!({"mode":"external"}),
    ] {
        store::set_setting(&f.app.store.lock().unwrap(), "frpc", &setting)?;
        for action in ["start", "restart", "verify", "test-connection"] {
            denied(
                call(
                    &f,
                    &cookie,
                    "POST",
                    &format!("/api/settings/frpc/{action}"),
                    json!({}),
                    json!({}),
                    false,
                ),
                "403:",
            );
        }
    }
    Ok(())
}

#[test]
fn shares_list_and_revoke_are_account_scoped_and_do_not_expose_bearer_tokens() -> Result<()> {
    let f = Fixture::new()?;
    f.grant(false, false)?;
    let owner = f.cookie(&f.owner)?;
    let member = f.cookie(&f.member)?;
    let share = json_reply(call(
        &f,
        &owner,
        "POST",
        "/api/shares",
        json!({"rootId":1,"path":"readme.txt"}),
        json!({}),
        true,
    )?);
    let token = share["url"].as_str().unwrap().rsplit('/').next().unwrap();
    let list = json_reply(call(
        &f,
        &owner,
        "GET",
        "/api/shares",
        json!({}),
        json!({}),
        true,
    )?);
    let id = list["items"][0]["id"].as_str().unwrap();
    assert_eq!(id, store::hash(token));
    assert!(!list.to_string().contains(token));
    assert_eq!(
        json_reply(call(
            &f,
            &member,
            "GET",
            "/api/shares",
            json!({}),
            json!({}),
            true
        )?)["items"],
        json!([])
    );
    call(
        &f,
        &member,
        "DELETE",
        &format!("/api/shares/{id}"),
        json!({}),
        json!({}),
        true,
    )?;
    assert_eq!(
        f.app
            .store
            .lock()
            .unwrap()
            .db
            .query_row("SELECT count(*) FROM shares", [], |r| r.get::<_, i64>(0))?,
        1
    );
    call(
        &f,
        &owner,
        "DELETE",
        &format!("/api/shares/{id}"),
        json!({}),
        json!({}),
        true,
    )?;
    assert_eq!(
        f.app
            .store
            .lock()
            .unwrap()
            .db
            .query_row("SELECT count(*) FROM shares", [], |r| r.get::<_, i64>(0))?,
        0
    );
    Ok(())
}

#[test]
fn credentials_enforce_unicode_character_and_bcrypt_byte_limits() {
    assert!(credentials(&json!({"username":"家人", "password":"密码".repeat(5)})).is_ok());
    for name in ["a", "a/b", "a b", "<owner>"] {
        assert!(credentials(&json!({"username":name, "password":"valid-password"})).is_err());
    }
    assert!(validate_password(&"a".repeat(72)).is_ok());
    for password in ["a".repeat(9), "a".repeat(73), "密".repeat(25)] {
        assert!(validate_password(&password).is_err());
    }
}

#[test]
fn anonymous_requests_cannot_reach_admin_or_file_handlers() -> Result<()> {
    let f = Fixture::new()?;
    for (method, path) in [
        ("GET", "/api/users"),
        ("POST", "/api/roots"),
        ("PUT", "/api/settings/locations"),
        ("DELETE", "/api/files/1/item"),
    ] {
        denied(
            call(
                &f,
                "",
                method,
                path,
                json!({}),
                json!({"path":"readme.txt"}),
                true,
            ),
            "401:",
        );
    }
    assert_eq!(fs::read(f.root.join("readme.txt"))?, b"original");
    Ok(())
}

#[test]
fn members_cannot_administer_accounts_roots_settings_or_ai() -> Result<()> {
    let f = Fixture::new()?;
    let cookie = f.cookie(&f.member)?;
    for (method, path) in [
        ("GET", "/api/users"),
        ("POST", "/api/users"),
        ("PUT", "/api/users/1/password"),
        ("PUT", "/api/users/2/access"),
        ("DELETE", "/api/users/1"),
        ("POST", "/api/roots"),
        ("DELETE", "/api/roots/1"),
        ("GET", "/api/host/folders"),
        ("GET", "/api/system/diagnostics"),
        ("PUT", "/api/settings/native"),
        ("PUT", "/api/settings/locations"),
        ("POST", "/api/photo-ai/pause"),
        ("POST", "/api/photo-faces/1/assign"),
    ] {
        denied(
            call(&f, &cookie, method, path, json!({}), json!({}), true),
            "403:",
        );
    }
    let s = f.app.store.lock().unwrap();
    assert_eq!(store::user_by_id(&s, 1)?.role, "owner");
    assert_eq!(store::user_by_id(&s, 2)?.role, "member");
    assert!(s.config.database_dir.ends_with("profile"));
    Ok(())
}

#[test]
fn setup_requires_local_request_and_cannot_replace_an_owner() -> Result<()> {
    let f = Fixture::new()?;
    denied(
        call(&f, "", "POST", "/api/setup", json!({}), json!({}), false),
        "403:",
    );
    denied(
        call(&f, "", "POST", "/api/setup", json!({}), json!({}), true),
        "409:",
    );
    for local in [true, false] {
        denied(
            call(
                &f,
                "",
                "POST",
                "/api/setup/storage/select",
                json!({}),
                json!({}),
                local,
            ),
            "403:",
        );
    }
    let status = json_reply(call(
        &f,
        "",
        "GET",
        "/api/setup/status",
        json!({}),
        json!({}),
        false,
    )?);
    assert_eq!(status["needsSetup"], false);
    assert!(status["dataDir"].is_null());
    Ok(())
}

#[test]
fn file_operations_enforce_independent_write_and_delete_grants() -> Result<()> {
    let f = Fixture::new()?;
    let cookie = f.cookie(&f.member)?;
    denied(
        call(
            &f,
            &cookie,
            "GET",
            "/api/files/1/download",
            json!({}),
            json!({"path":"readme.txt"}),
            false,
        ),
        "403:",
    );
    f.grant(false, false)?;
    assert!(matches!(
        call(
            &f,
            &cookie,
            "GET",
            "/api/files/1/download",
            json!({}),
            json!({"path":"readme.txt"}),
            false
        )?,
        Reply::File(_, true)
    ));
    denied(
        call(
            &f,
            &cookie,
            "POST",
            "/api/files/1/mkdir",
            json!({"name":"new"}),
            json!({}),
            false,
        ),
        "403:",
    );
    denied(
        call(
            &f,
            &cookie,
            "DELETE",
            "/api/files/1/item",
            json!({}),
            json!({"path":"readme.txt"}),
            false,
        ),
        "403:",
    );
    f.grant(true, false)?;
    call(
        &f,
        &cookie,
        "POST",
        "/api/files/1/mkdir",
        json!({"name":"new"}),
        json!({}),
        false,
    )?;
    denied(
        call(
            &f,
            &cookie,
            "PATCH",
            "/api/files/1/rename",
            json!({"path":"readme.txt","name":"renamed.txt"}),
            json!({}),
            false,
        ),
        "403:",
    );
    f.grant(false, true)?;
    denied(
        call(
            &f,
            &cookie,
            "PATCH",
            "/api/files/1/rename",
            json!({"path":"readme.txt","name":"renamed.txt"}),
            json!({}),
            false,
        ),
        "403:",
    );
    call(
        &f,
        &cookie,
        "DELETE",
        "/api/files/1/item",
        json!({}),
        json!({"path":"readme.txt"}),
        false,
    )?;
    assert!(!f.root.join("readme.txt").exists());
    assert!(f.root.join("new").is_dir());
    Ok(())
}

#[test]
fn root_listing_hides_ungranted_roots_and_host_paths() -> Result<()> {
    let f = Fixture::new()?;
    let cookie = f.cookie(&f.member)?;
    let result = json_reply(call(
        &f,
        &cookie,
        "GET",
        "/api/roots",
        json!({}),
        json!({}),
        false,
    )?);
    assert_eq!(result["roots"], json!([]));
    f.grant(true, false)?;
    let result = json_reply(call(
        &f,
        &cookie,
        "GET",
        "/api/roots",
        json!({}),
        json!({}),
        false,
    )?);
    assert_eq!(result["roots"].as_array().unwrap().len(), 1);
    assert!(result["roots"][0]["path"].is_null());
    assert_eq!(result["roots"][0]["canDelete"], false);
    Ok(())
}

#[test]
fn existing_shares_recheck_permissions_and_expiry() -> Result<()> {
    let f = Fixture::new()?;
    f.grant(false, false)?;
    let cookie = f.cookie(&f.member)?;
    let value = json_reply(call(
        &f,
        &cookie,
        "POST",
        "/api/shares",
        json!({"rootId":1,"path":"readme.txt"}),
        json!({}),
        false,
    )?);
    let url = url::Url::parse(value["url"].as_str().unwrap())?;
    assert!(matches!(
        call(&f, "", "GET", url.path(), json!({}), json!({}), false)?,
        Reply::File(_, true)
    ));
    denied(
        call(&f, "", "POST", url.path(), json!({}), json!({}), false),
        "405:",
    );
    f.app
        .store
        .lock()
        .unwrap()
        .db
        .execute("DELETE FROM root_permissions", [])?;
    denied(
        call(&f, "", "GET", url.path(), json!({}), json!({}), false),
        "403:",
    );
    f.grant(false, false)?;
    f.app
        .store
        .lock()
        .unwrap()
        .db
        .execute("UPDATE shares SET expires_at=0", [])?;
    denied(
        call(&f, "", "GET", url.path(), json!({}), json!({}), false),
        "404:",
    );
    Ok(())
}

#[test]
fn password_reset_revokes_old_sessions_without_changing_grants() -> Result<()> {
    let f = Fixture::new()?;
    f.grant(true, false)?;
    let old = f.cookie(&f.member)?;
    let mut s = f.app.store.lock().unwrap();
    let new = change_password(&mut s, f.member.id, "replacement-password", true)?.unwrap();
    assert!(store::authenticate(&s, &old).is_err());
    assert_eq!(
        store::authenticate(&s, &format!("homenas_rust={new}"))?.uuid,
        f.member.uuid
    );
    assert!(store::permission(&s, &f.member, 1, true, false).is_ok());
    assert!(change_password(&mut s, f.member.id, "admin-replacement", false)?.is_none());
    assert!(store::authenticate(&s, &format!("homenas_rust={new}")).is_err());
    Ok(())
}
