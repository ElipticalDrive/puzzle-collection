//! The server's own cookie: `account.expiry.tag`, the tag an HMAC over the
//! rest under a secret kept beside the saves. Nothing is stored per session.

use crate::base64url;
use ring::{digest, hmac, rand};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// How long a cookie is good for, in seconds. A write renews it once half of that is gone.
pub const LIFE: u64 = 90 * 24 * 3600;

/// The directory name of an account: half a SHA-256 of who it is, in hex.
pub fn account_of(provider: &str, subject: &str) -> String {
    let hash = digest::digest(&digest::SHA256, format!("efpc {provider} {subject}").as_bytes());
    hash.as_ref()[..16].iter().map(|b| format!("{b:02x}")).collect()
}

pub struct Sessions {
    key: hmac::Key,
}

impl Sessions {
    /// With the secret in `path`, made at the first start.
    pub fn open(path: &Path) -> io::Result<Self> {
        let secret = match fs::read(path) {
            Ok(secret) => secret,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let random = rand::SystemRandom::new();
                let made: [u8; 32] =
                    rand::generate(&random).map_err(|_| io::Error::other("no random numbers"))?.expose();
                // Under another name first: a crash leaves no half a secret.
                let part = path.with_extension("tmp");
                let _ = fs::remove_file(&part);
                let mut file = private().create_new(true).open(&part)?;
                file.write_all(&made)?;
                file.sync_all()?;
                fs::rename(&part, path)?;
                made.to_vec()
            }
            Err(e) => return Err(e),
        };
        if secret.len() != 32 {
            return Err(io::Error::other("is not a secret of 32 bytes; delete it to have a new one made"));
        }
        Ok(Sessions { key: hmac::Key::new(hmac::HMAC_SHA256, &secret) })
    }

    fn tagged(body: &str) -> String {
        format!("efpc cookie 1 {body}")
    }

    /// The cookie's value for an account.
    pub fn issue(&self, account: &str, now: u64) -> String {
        let body = format!("{account}.{}", now + LIFE);
        let tag = hmac::sign(&self.key, Self::tagged(&body).as_bytes());
        format!("{body}.{}", base64url::encode(tag.as_ref()))
    }

    /// The account and the expiry of a cookie this server made that is still good.
    pub fn check(&self, cookie: &str, now: u64) -> Option<(String, u64)> {
        let (body, tag) = cookie.rsplit_once('.')?;
        hmac::verify(&self.key, Self::tagged(body).as_bytes(), &base64url::decode(tag)?).ok()?;
        let (account, expiry) = body.split_once('.')?;
        let expiry = expiry.parse().ok()?;
        (expiry > now).then(|| (account.to_owned(), expiry))
    }
}

/// Files only this user may read.
pub fn private() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Temp;

    #[test]
    fn cookies_hold_and_expire() {
        let dir = Temp::new();
        let path = dir.0.join("secret");
        let sessions = Sessions::open(&path).unwrap();
        let account = account_of("google", "1234567890");
        let cookie = sessions.issue(&account, 1000);
        assert_eq!(sessions.check(&cookie, 1000), Some((account.clone(), 1000 + LIFE)));
        assert!(sessions.check(&cookie, 999 + LIFE).is_some());
        assert_eq!(sessions.check(&cookie, 1000 + LIFE), None, "expired");
        // The secret outlives the process.
        assert!(Sessions::open(&path).unwrap().check(&cookie, 1000).is_some());
    }

    #[test]
    fn forged_cookies_are_refused() {
        let (dir, other) = (Temp::new(), Temp::new());
        let sessions = Sessions::open(&dir.0.join("secret")).unwrap();
        let cookie = sessions.issue(&account_of("google", "1"), 1000);
        let (body, tag) = cookie.rsplit_once('.').unwrap();
        let (account, _) = body.split_once('.').unwrap();
        let foreign = Sessions::open(&other.0.join("secret")).unwrap().issue(account, 1000);
        let forged = [
            format!("{}.{}.{tag}", account_of("google", "2"), 1000 + LIFE),
            format!("{account}.{}.{tag}", 2000 + LIFE),
            format!("{body}."),
            body.to_owned(),
            foreign,
            String::new(),
            "..".into(),
        ];
        for cookie in forged {
            assert_eq!(sessions.check(&cookie, 1000), None, "{cookie}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_secret_is_private_and_whole() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Temp::new();
        let path = dir.0.join("secret");
        Sessions::open(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        fs::write(&path, b"short").unwrap();
        assert!(Sessions::open(&path).is_err());
    }

    #[test]
    fn accounts_do_not_show_who_they_are() {
        let account = account_of("google", "1234567890");
        assert!(account.len() == 32 && !account.contains("1234567890"));
        assert_ne!(account, account_of("test", "1234567890"));
    }
}
