use super::*;
use crate::test_support::Fixture;

#[test]
fn permission_matrix_requires_each_requested_capability() -> Result<()> {
    let f = Fixture::new()?;
    assert!(permission(&f.app.store.lock().unwrap(), &f.member, 1, false, false).is_err());
    for write in [false, true] {
        for delete in [false, true] {
            f.grant(write, delete)?;
            let s = f.app.store.lock().unwrap();
            for want_write in [false, true] {
                for want_delete in [false, true] {
                    assert_eq!(
                        permission(&s, &f.member, 1, want_write, want_delete).is_ok(),
                        (!want_write || write) && (!want_delete || delete)
                    );
                    assert!(permission(&s, &f.owner, 1, want_write, want_delete).is_ok());
                }
            }
        }
    }
    assert!(permission(&f.app.store.lock().unwrap(), &f.owner, 999, false, false).is_err());
    Ok(())
}

#[test]
fn cached_identity_cannot_bypass_revocation_or_demotion() -> Result<()> {
    let f = Fixture::new()?;
    f.grant(true, true)?;
    let s = f.app.store.lock().unwrap();
    assert!(permission(&s, &f.member, 1, true, true).is_ok());
    s.db.execute("DELETE FROM root_permissions", [])?;
    assert!(permission(&s, &f.member, 1, false, false).is_err());
    s.db.execute("UPDATE users SET role='member' WHERE id=1", [])?;
    assert!(permission(&s, &f.owner, 1, false, false).is_err());
    Ok(())
}

#[test]
fn reused_user_id_does_not_reactivate_an_old_request_identity() -> Result<()> {
    let f = Fixture::new()?;
    let s = f.app.store.lock().unwrap();
    s.db.execute("DELETE FROM users WHERE id=2", [])?;
    assert!(permission(&s, &f.member, 1, false, false).is_err());
    s.db.execute("INSERT INTO users(id,username,password_hash,role) VALUES(2,'replacement','unused','owner')", [])?;
    assert_ne!(user_by_id(&s, 2)?.uuid, f.member.uuid);
    assert!(permission(&s, &f.member, 1, true, true).is_err());
    assert!(permission(&s, &user_by_id(&s, 2)?, 1, true, true).is_ok());
    Ok(())
}
