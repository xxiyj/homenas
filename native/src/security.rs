use crate::store::{self, App, Store, User};
use anyhow::{Result, bail};
use axum::http::HeaderMap;
use rusqlite::{OptionalExtension, params};
use std::net::IpAddr;

const NETWORK_WINDOW: i64 = 15 * 60;
const AUTH_TTL: std::time::Duration = std::time::Duration::from_secs(300);

#[derive(Debug)]
pub struct LoginThrottle {
    pub retry_after: i64,
}
impl std::fmt::Display for LoginThrottle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "429:密码验证失败过多，请稍后重试")
    }
}
impl std::error::Error for LoginThrottle {}
fn account_key(username: &str) -> String {
    format!("account:{}", store::hash(username.to_ascii_lowercase()))
}
pub fn initialize(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS auth_failures (key TEXT PRIMARY KEY, failures INTEGER NOT NULL, started_at INTEGER NOT NULL);")?;
    Ok(())
}
pub fn clear_account(s: &Store, username: &str) -> Result<()> {
    s.db.execute(
        "DELETE FROM auth_failures WHERE key=?1 OR key LIKE ?2",
        params![
            account_key(username),
            format!("{}:%", account_key(username))
        ],
    )?;
    Ok(())
}
fn keys(source: &str, username: &str) -> Vec<String> {
    let mut keys = vec![format!("{}:{}", account_key(username), store::hash(source))];
    // Only the HTTP boundary assigns this trusted label. Tunnel and forwarded
    // loopback traffic use separate buckets and cannot lock the local console out.
    if source != "local" {
        keys.extend([
            format!("source:{}", store::hash(source)),
            "global:remote".into(),
        ]);
    }
    keys
}
fn delay(failures: i64) -> i64 {
    if failures < 3 {
        0
    } else {
        (1i64 << (failures - 3).min(5)).min(30)
    }
}
fn check_limits(
    db: &rusqlite::Connection,
    source: &str,
    username: &str,
    now: i64,
) -> Result<Vec<String>> {
    db.execute(
        "DELETE FROM auth_failures WHERE started_at<=?1",
        [now - NETWORK_WINDOW],
    )?;
    let keys = keys(source, username);
    for key in &keys {
        let row = db
            .query_row(
                "SELECT failures,started_at FROM auth_failures WHERE key=?1",
                [key],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()?;
        if let Some((count, last)) = row {
            let window = if key.starts_with("account:") {
                delay(count)
            } else if count >= if key.starts_with("source:") { 64 } else { 128 } {
                30
            } else {
                0
            };
            if last + window > now {
                return Err(LoginThrottle {
                    retry_after: last + window - now,
                }
                .into());
            }
        }
    }
    Ok(keys)
}
struct CachedCredential {
    user: User,
    password_hash: String,
    instance: String,
    verified_at: std::time::Instant,
}
pub struct CredentialCache {
    key: zeroize::Zeroizing<Vec<u8>>,
    entries: std::collections::HashMap<[u8; 32], CachedCredential>,
}
impl CredentialCache {
    pub fn new() -> Self {
        use rand::RngCore;
        let mut key = vec![0; 32];
        rand::thread_rng().fill_bytes(&mut key);
        Self {
            key: zeroize::Zeroizing::new(key),
            entries: Default::default(),
        }
    }
    fn digest(&self, username: &str, password: &str) -> [u8; 32] {
        use hmac::{Hmac, Mac};
        let mut h = Hmac::<sha2::Sha256>::new_from_slice(&self.key).unwrap();
        h.update(username.to_ascii_lowercase().as_bytes());
        h.update(&[0]);
        h.update(password.as_bytes());
        h.finalize().into_bytes().into()
    }
}
pub struct PasswordCheck {
    username: String,
    password: zeroize::Zeroizing<String>,
    source: String,
    row: Option<(User, String)>,
    instance: String,
}
impl PasswordCheck {
    pub fn identity(&self) -> Option<(String, String)> {
        self.row
            .as_ref()
            .map(|(_, h)| (self.instance.clone(), h.clone()))
    }
    pub fn prepare(s: &Store, source: &str, username: &str, password: &str) -> Result<Self> {
        check_limits(&s.db, source, username, chrono::Utc::now().timestamp())?;
        let row =
            s.db.query_row(
                "SELECT id,password_hash FROM users WHERE username=?1",
                [username],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .map(|(id, hash)| store::user_by_id(s, id).map(|u| (u, hash)))
            .transpose()?;
        Ok(Self {
            username: username.into(),
            password: zeroize::Zeroizing::new(password.into()),
            source: source.into(),
            row,
            instance: s.instance.clone(),
        })
    }
    // Call without holding Store: the expensive bcrypt work cannot serialize APIs.
    pub fn verify(self, app: &App) -> Result<User> {
        let digest = app
            .credentials
            .lock()
            .unwrap()
            .digest(&self.username, &self.password);
        let cached = {
            let mut cache = app.credentials.lock().unwrap();
            cache
                .entries
                .retain(|_, v| v.verified_at.elapsed() < AUTH_TTL);
            cache.entries.get(&digest).is_some_and(|v| {
                v.instance == self.instance
                    && self
                        .row
                        .as_ref()
                        .is_some_and(|(u, h)| u.uuid == v.user.uuid && *h == v.password_hash)
            })
        };
        let valid_length = self.username.len() <= 128 && self.password.len() <= 72;
        let valid = cached
            || (bcrypt::verify(
                if valid_length { &self.password } else { "" },
                self.row
                    .as_ref()
                    .map(|(_, h)| h.as_str())
                    .unwrap_or(&app.dummy_password),
            )
            .unwrap_or(false)
                && valid_length
                && self.row.is_some());
        let s = app.store.lock().unwrap();
        if s.instance != self.instance {
            bail!("409:数据位置已变更，请重试");
        }
        if valid {
            let (user, hash) = self.row.unwrap();
            let current = store::user_by_id(&s, user.id).ok();
            let current_hash =
                s.db.query_row(
                    "SELECT password_hash FROM users WHERE id=?1",
                    [user.id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?;
            if current.as_ref().is_none_or(|u| u.uuid != user.uuid)
                || current_hash.as_deref() != Some(&hash)
            {
                bail!("401:账号或密码已变更");
            }
            // Every hit revalidates the account identity, role and password hash.
            let user = current.unwrap();
            clear_account(&s, &self.username)?;
            if !cached {
                let mut cache = app.credentials.lock().unwrap();
                if cache.entries.len() >= 512 {
                    cache.entries.clear();
                }
                cache.entries.insert(
                    digest,
                    CachedCredential {
                        user: user.clone(),
                        password_hash: hash,
                        instance: self.instance,
                        verified_at: std::time::Instant::now(),
                    },
                );
            }
            return Ok(user);
        }
        let now = chrono::Utc::now().timestamp();
        let tx = s.db.unchecked_transaction()?;
        for key in keys(&self.source, &self.username) {
            tx.execute("INSERT INTO auth_failures VALUES(?1,1,?2) ON CONFLICT(key) DO UPDATE SET failures=failures+1,started_at=excluded.started_at",params![key,now])?;
        }
        tx.commit()?;
        bail!("401:账号或密码错误")
    }
}
pub fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map(|ip| private_ip(ip.into()))
            .unwrap_or(ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()),
    }
}
fn host_ip(headers: &HeaderMap) -> Option<IpAddr> {
    let host = headers.get("Host")?.to_str().ok()?;
    let authority: axum::http::uri::Authority = host.parse().ok()?;
    let host = authority
        .host()
        .trim_start_matches('[')
        .trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") {
        return Some(IpAddr::from([127, 0, 0, 1]));
    }
    host.parse().ok()
}
fn forwarded(headers: &HeaderMap) -> bool {
    [
        "forwarded",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-forwarded-proto",
        "x-real-ip",
    ]
    .iter()
    .any(|k| headers.contains_key(*k))
}
pub fn local_request(peer: IpAddr, headers: &HeaderMap, tunnel: bool) -> bool {
    !tunnel
        && peer.is_loopback()
        && !forwarded(headers)
        && host_ip(headers).is_some_and(|ip| ip.is_loopback())
}
pub fn allow_dav(peer: IpAddr, headers: &HeaderMap, tunnel: bool) -> bool {
    !tunnel && private_ip(peer) && !forwarded(headers) && host_ip(headers).is_some_and(private_ip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Fixture;
    fn login(f: &Fixture, password: &str) -> Result<User> {
        let check =
            PasswordCheck::prepare(&f.app.store.lock().unwrap(), "local", "member", password)?;
        check.verify(&f.app)
    }
    #[test]
    fn cached_credentials_recheck_password_role_and_account_identity() -> Result<()> {
        let f = Fixture::new()?;
        assert_eq!(login(&f, "fixture-password")?.role, "member");
        assert_eq!(f.app.credentials.lock().unwrap().entries.len(), 1);
        f.app
            .store
            .lock()
            .unwrap()
            .db
            .execute("UPDATE users SET role='owner' WHERE id=2", [])?;
        assert_eq!(login(&f, "fixture-password")?.role, "owner");
        let changed = bcrypt::hash("changed-password", 4)?;
        f.app
            .store
            .lock()
            .unwrap()
            .db
            .execute("UPDATE users SET password_hash=?1 WHERE id=2", [&changed])?;
        assert!(login(&f, "fixture-password").is_err());
        assert!(login(&f, "changed-password").is_ok());
        // A captured check must not authenticate a replacement account with a reused id/hash.
        let check = PasswordCheck::prepare(
            &f.app.store.lock().unwrap(),
            "local",
            "member",
            "changed-password",
        )?;
        f.app.store.lock().unwrap().db.execute(
            "UPDATE account_identities SET uuid='replacement' WHERE user_id=2",
            [],
        )?;
        assert!(check.verify(&f.app).is_err());
        Ok(())
    }
    #[test]
    fn expired_cache_requires_password_verification_again() -> Result<()> {
        let f = Fixture::new()?;
        login(&f, "fixture-password")?;
        for entry in f.app.credentials.lock().unwrap().entries.values_mut() {
            entry.verified_at -= AUTH_TTL;
        }
        let check = PasswordCheck::prepare(
            &f.app.store.lock().unwrap(),
            "local",
            "member",
            "fixture-password",
        )?;
        // Expired entries are removed even when a concurrent password change rejects the result.
        f.app
            .store
            .lock()
            .unwrap()
            .db
            .execute("UPDATE users SET password_hash='changed' WHERE id=2", [])?;
        assert!(check.verify(&f.app).is_err());
        assert!(f.app.credentials.lock().unwrap().entries.is_empty());
        Ok(())
    }
    #[test]
    fn dav_requires_direct_private_address_and_never_accepts_tunnels() {
        let mut headers = HeaderMap::new();
        headers.insert("Host", "192.168.1.10:4173".parse().unwrap());
        assert!(allow_dav("192.168.1.20".parse().unwrap(), &headers, false));
        assert!(!allow_dav("8.8.8.8".parse().unwrap(), &headers, false));
        assert!(!allow_dav("127.0.0.1".parse().unwrap(), &headers, true));
        headers.insert("Host", "nas.example.com".parse().unwrap());
        assert!(!allow_dav("127.0.0.1".parse().unwrap(), &headers, false));
        headers.insert("Host", "127.0.0.1:4173".parse().unwrap());
        headers.insert("X-Forwarded-For", "192.168.1.20".parse().unwrap());
        assert!(!allow_dav("127.0.0.1".parse().unwrap(), &headers, false));
        assert!(!local_request(
            "127.0.0.1".parse().unwrap(),
            &headers,
            false
        ));
    }
    #[test]
    fn throttle_identity_matches_sqlite_nocase() {
        assert_eq!(account_key("Owner"), account_key("OWNER"));
        assert_ne!(account_key("Ä"), account_key("ä"));
    }
    #[test]
    fn delays_are_short_and_local_isolated_from_tunnel() -> Result<()> {
        let db = rusqlite::Connection::open_in_memory()?;
        initialize(&db)?;
        let now = 200_000;
        for key in keys("tunnel:127.0.0.1", "owner") {
            db.execute(
                "INSERT INTO auth_failures VALUES(?1,200,?2)",
                params![key, now],
            )?;
        }
        assert!(check_limits(&db, "tunnel:127.0.0.1", "OWNER", now).is_err());
        assert!(check_limits(&db, "local", "owner", now).is_ok());
        assert!(check_limits(&db, "tunnel:127.0.0.1", "owner", now + 30).is_ok());
        assert_eq!(delay(2), 0);
        assert_eq!(delay(3), 1);
        assert_eq!(delay(100), 30);
        Ok(())
    }
}
