use super::*;
use crate::test_support::Fixture;

#[test]
fn independent_readers_are_readonly_and_observe_committed_wal_changes() -> Result<()> {
    let f = Fixture::new()?;
    let reader = f.app.read()?;
    assert!(reader.db.execute("DELETE FROM users", []).is_err());
    assert!(
        reader
            .notes
            .execute("CREATE TABLE forbidden(id INTEGER)", [])
            .is_err()
    );
    let writer = f.app.store.lock().unwrap();
    let tx = writer.db.unchecked_transaction()?;
    tx.execute("UPDATE users SET username='pending' WHERE id=2", [])?;
    assert_eq!(
        reader
            .db
            .query_row("SELECT username FROM users WHERE id=2", [], |r| r
                .get::<_, String>(0))?,
        "member"
    );
    tx.commit()?;
    assert_eq!(
        reader
            .db
            .query_row("SELECT username FROM users WHERE id=2", [], |r| r
                .get::<_, String>(0))?,
        "pending"
    );
    Ok(())
}

#[test]
fn cached_readers_refresh_configuration_and_reopen_after_instance_change() -> Result<()> {
    let f = Fixture::new()?;
    {
        let r = f.app.read()?;
        assert!(!r.config.dav_enabled);
    }
    {
        let mut s = f.app.store.lock().unwrap();
        s.config.dav_enabled = true;
        s.instance = "new-instance".into();
    }
    let r = f.app.read()?;
    assert!(r.config.dav_enabled);
    assert_eq!(r.instance, "new-instance");
    Ok(())
}
