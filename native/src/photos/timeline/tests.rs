use super::*;
use crate::test_support::Fixture;

fn fixture() -> Result<Fixture> {
    let f = Fixture::new()?;
    {
        let s = f.app.store.lock().unwrap();
        s.db.execute(
            "INSERT INTO roots(id,name,path) VALUES(2,'private',?1)",
            [f.root.join("private").to_string_lossy().as_ref()],
        )?;
        store::set_setting(&s, "photoLocations", &json!([1, 2]))?;
        for (root, path, taken) in [
            (1, "b.jpg", "2024-06-01T12:00:00Z"),
            (1, "a.jpg", "2024-06-01T12:00:00Z"),
            (1, "new.jpg", "2025-12-31T16:30:00Z"),
            (1, "thumbnail/hidden.jpg", "2026-06-01T12:00:00Z"),
            (2, "private.jpg", "2026-06-01T12:00:00Z"),
        ] {
            s.db.execute("INSERT INTO photos(root_id,relative_path,size,mtime_ms,taken_at) VALUES(?1,?2,100,123,?3)", params![root,path,taken])?;
        }
    }
    Ok(f)
}
fn page(f: &Fixture, user: &User, q: Value) -> Result<Value> {
    match list(&f.app.store.lock().unwrap(), user, &["photos"], &q)? {
        Reply::Json(200, value, _) => Ok(value),
        _ => panic!("expected photo page"),
    }
}

#[test]
fn subsequent_pages_skip_summary_and_multiple_roots_use_index_order() -> Result<()> {
    let f = fixture()?;
    let first = page(&f, &f.owner, json!({"limit":1,"timeline":"1"}))?;
    let second = page(
        &f,
        &f.owner,
        json!({"limit":1,"timeline":"0","cursor":first["nextCursor"]}),
    )?;
    assert_eq!(second["summaryIncluded"], false);
    assert!(second["total"].is_null());
    assert_eq!(second["years"], json!([]));
    let s = f.app.store.lock().unwrap();
    let (selection, values) = photo_selection(&s, &f.owner, &json!({}))?;
    let plan=s.db.prepare(&format!("EXPLAIN QUERY PLAN SELECT p.root_id,p.relative_path,p.taken_at {selection} ORDER BY p.taken_at DESC,p.relative_path,p.root_id LIMIT 48"))?.query_map(rusqlite::params_from_iter(values),|r|r.get::<_,String>(3))?.collect::<rusqlite::Result<Vec<_>>>()?.join("\n");
    assert!(plan.contains("photos_time_path_root"), "{plan}");
    assert!(!plan.contains("TEMP B-TREE FOR ORDER BY"), "{plan}");
    Ok(())
}

#[test]
fn summary_and_page_share_permissions_exclusions_and_timezone() -> Result<()> {
    let f = fixture()?;
    assert_eq!(page(&f, &f.member, json!({}))?["total"], 0);
    f.grant(false, false)?;
    let result = page(&f, &f.member, json!({"limit":1,"timeZone":"Asia/Shanghai"}))?;
    assert_eq!(result["total"], 3);
    assert_eq!(result["items"].as_array().unwrap().len(), 1);
    assert_eq!(result["items"][0]["path"], "new.jpg");
    assert_eq!(
        result["years"],
        json!([{"year":2026,"count":1},{"year":2024,"count":2}])
    );
    f.app
        .store
        .lock()
        .unwrap()
        .db
        .execute("DELETE FROM root_permissions", [])?;
    let result = page(&f, &f.member, json!({}))?;
    assert_eq!(result["total"], 0);
    assert_eq!(result["items"], json!([]));
    assert_eq!(result["years"], json!([]));
    Ok(())
}

#[test]
fn cursor_is_bound_to_user_and_filters_with_stable_tied_ordering() -> Result<()> {
    let f = fixture()?;
    f.grant(false, false)?;
    let first = page(&f, &f.member, json!({"limit":1}))?;
    let cursor = first["nextCursor"].as_str().unwrap();
    let second = page(&f, &f.member, json!({"limit":2,"cursor":cursor}))?;
    assert_eq!(second["items"][0]["path"], "a.jpg");
    assert_eq!(second["items"][1]["path"], "b.jpg");
    assert!(second["nextCursor"].is_null());
    assert!(page(&f, &f.owner, json!({"cursor":cursor})).is_err());
    assert!(page(&f, &f.member, json!({"cursor":cursor,"q":"a"})).is_err());
    assert!(page(&f, &f.member, json!({"cursor":"invalid"})).is_err());
    Ok(())
}

#[test]
fn albums_and_favorites_remain_private_to_their_account() -> Result<()> {
    let f = fixture()?;
    f.grant(false, false)?;
    {
        let s = f.app.store.lock().unwrap();
        s.db.execute(
            "INSERT INTO albums(id,user_id,name) VALUES(1,1,'owner album')",
            [],
        )?;
        s.db.execute("INSERT INTO album_photos VALUES(1,1,'a.jpg')", [])?;
        s.db.execute("INSERT INTO favorites VALUES(1,1,'a.jpg')", [])?;
    }
    assert_eq!(page(&f, &f.owner, json!({"albumId":1}))?["total"], 1);
    assert!(page(&f, &f.member, json!({"albumId":1})).is_err());
    assert_eq!(page(&f, &f.member, json!({"favorite":1}))?["total"], 0);
    assert_eq!(page(&f, &f.owner, json!({"favorite":1}))?["total"], 1);
    Ok(())
}
