use super::*;
use crate::test_support::Fixture;

#[test]
fn locate_preserves_unicode_spaces_and_shared_root_boundaries() -> Result<()> {
    let f = Fixture::new()?;
    let s = f.app.store.lock().unwrap();
    for (path, relative) in [
        ("/webdav/1", ""),
        ("/webdav/1/", ""),
        ("/webdav/1/相册/假日 照片.jpg", "相册/假日 照片.jpg"),
    ] {
        let (id, rel, resolved) = locate(&s, &f.owner, path, false, false)?;
        assert_eq!(id, 1);
        assert_eq!(rel, relative);
        assert!(paths::within(&resolved, &f.root));
        assert!(resolved.ends_with(relative));
    }
    Ok(())
}

#[test]
fn locate_rejects_traversal_device_names_ads_and_internal_files() -> Result<()> {
    let f = Fixture::new()?;
    let s = f.app.store.lock().unwrap();
    for path in [
        "/webdav",
        "/webdav/",
        "/files/1/x",
        "/webdav/not-a-root/x",
        "/webdav/999/x",
        "/webdav/1/../outside",
        "/webdav/1/sub/../../outside",
        "/webdav/1/sub\\..\\outside",
        "/webdav/1//absolute",
        "/webdav/1/\\absolute",
        "/webdav/1/C:\\outside",
        "/webdav/1/CON.txt",
        "/webdav/1/a:stream",
        "/webdav/1/name.",
        "/webdav/1/.homenas-notes-key",
        "/webdav/1/a\0b",
    ] {
        assert!(locate(&s, &f.owner, path, true, true).is_err(), "{path:?}");
    }
    Ok(())
}

#[test]
fn locate_uses_current_read_write_delete_permissions() -> Result<()> {
    let f = Fixture::new()?;
    for write in [false, true] {
        for delete in [false, true] {
            f.grant(write, delete)?;
            let s = f.app.store.lock().unwrap();
            for want_write in [false, true] {
                for want_delete in [false, true] {
                    assert_eq!(
                        locate(
                            &s,
                            &f.member,
                            "/webdav/1/readme.txt",
                            want_write,
                            want_delete
                        )
                        .is_ok(),
                        (!want_write || write) && (!want_delete || delete)
                    );
                }
            }
        }
    }
    let s = f.app.store.lock().unwrap();
    s.db.execute("DELETE FROM root_permissions", [])?;
    assert!(locate(&s, &f.member, "/webdav/1/readme.txt", false, false).is_err());
    Ok(())
}

#[test]
fn locate_rejects_application_data_inside_an_otherwise_shared_directory() -> Result<()> {
    let f = Fixture::new()?;
    let s = f.app.store.lock().unwrap();
    s.db.execute(
        "INSERT INTO roots(id,name,path) VALUES(2,'parent',?1)",
        [f.root.parent().unwrap().to_string_lossy().as_ref()],
    )?;
    for rel in [
        "profile",
        "profile/homenas-rust.sqlite",
        "profile/notes/.homenas-notes-key",
        "profile/cache/x",
    ] {
        assert!(locate(&s, &f.owner, &format!("/webdav/2/{rel}"), true, true).is_err());
    }
    Ok(())
}

fn headers(dest: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("Host", "127.0.0.1:4173".parse().unwrap());
    headers.insert("Destination", dest.parse().unwrap());
    headers
}

#[test]
fn destination_checks_server_authority_and_decodes_once() -> Result<()> {
    let f = Fixture::new()?;
    let s = f.app.store.lock().unwrap();
    let (_, rel, _) = destination(
        &s,
        &f.owner,
        &headers("http://127.0.0.1:4173/webdav/1/%E7%85%A7%E7%89%87%20a.jpg"),
    )?;
    assert_eq!(rel, "照片 a.jpg");
    for dest in [
        "http://outside.example/webdav/1/x",
        "http://127.0.0.1:4174/webdav/1/x",
        "http://user@127.0.0.1:4173/webdav/1/x",
        "http://127.0.0.1:4173/files/1/x",
        "http://127.0.0.1:4173/webdav/1/a%2f..%2f..%2foutside",
        "http://127.0.0.1:4173/webdav/1/a%5c..%5coutside",
        "http://127.0.0.1:4173/webdav/1/%FF",
        "http://127.0.0.1:4173/webdav/1/a%3astream",
        "http://127.0.0.1:4173/webdav/1/999%00",
    ] {
        assert!(destination(&s, &f.owner, &headers(dest)).is_err(), "{dest}");
    }
    let (_, rel, _) = destination(
        &s,
        &f.owner,
        &headers("http://127.0.0.1:4173/webdav/1/%252e%252e"),
    )?;
    assert_eq!(rel, "%2e%2e"); // A literal filename, never a second traversal decode.
    Ok(())
}

#[test]
fn destination_requires_permissions_on_target_root() -> Result<()> {
    let f = Fixture::new()?;
    for (write, delete, allowed) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, true),
    ] {
        f.grant(write, delete)?;
        let s = f.app.store.lock().unwrap();
        assert_eq!(
            destination(
                &s,
                &f.member,
                &headers("http://127.0.0.1:4173/webdav/1/new.txt")
            )
            .is_ok(),
            allowed
        );
    }
    Ok(())
}
