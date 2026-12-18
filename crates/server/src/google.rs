//! Who a Google ID token speaks for: the check of its signature against
//! Google's published keys, and of its claims.

use crate::base64url;
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use rustls::pki_types::ServerName;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, oneshot};

const HOST: &str = "www.googleapis.com";
const PATH: &str = "/oauth2/v3/certs";
const ISSUERS: [&str; 2] = ["https://accounts.google.com", "accounts.google.com"];
/// Seconds between two fetches of the keys, whatever is asked.
const FETCH_GAP: u64 = 60;
/// Keys older than this many seconds are fetched again: Google withdraws old ones.
const KEYS_AGE: u64 = 24 * 3600;
/// The whole fetch may take this long.
const FETCH_TIME: Duration = Duration::from_secs(10);
/// The key list is under 2 KB; more than this is not it.
const KEYS_SIZE: u64 = 64 * 1024;

/// Returns the key list as JSON. Blocking: called on a thread of its own.
pub type Fetch = Arc<dyn Fn() -> Result<Vec<u8>, String> + Send + Sync>;

#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// The token is no good, and why.
    Token(&'static str),
    /// Google's keys could not be had, so nothing can be said of the token.
    NoKeys,
}

struct Key {
    id: String,
    n: Vec<u8>,
    e: Vec<u8>,
}

#[derive(Default)]
struct Keys {
    list: Vec<Key>,
    /// When `list` was fetched, and when a fetch was last tried (Unix seconds).
    fetched: Option<u64>,
    tried: Option<u64>,
}

impl Keys {
    fn find(&self, id: &str) -> Option<&Key> {
        self.list.iter().find(|k| k.id == id)
    }
}

/// Whether `gap` seconds have passed since `then`; a clock set back counts as passed.
fn passed(then: Option<u64>, now: u64, gap: u64) -> bool {
    then.is_none_or(|then| now < then || now - then >= gap)
}

pub struct Verifier {
    client_id: String,
    fetch: Fetch,
    keys: Mutex<Keys>,
}

impl Verifier {
    pub fn new(client_id: String, fetch: Fetch) -> Self {
        Verifier { client_id, fetch, keys: Mutex::default() }
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// The `sub` of a good token: Google's lasting name for the account.
    pub async fn subject(&self, token: &str, now: u64) -> Result<String, Refusal> {
        use Refusal::Token;
        let (signed, signature) = token.rsplit_once('.').ok_or(Token("not a token"))?;
        let (header, claims) = signed.split_once('.').ok_or(Token("not a token"))?;
        let header = json(header).ok_or(Token("not a token"))?;
        // The one algorithm, whatever the token claims: `none` and HMAC under the public key are old tricks.
        if header["alg"] != "RS256" {
            return Err(Token("not signed with RS256"));
        }
        let id = header["kid"].as_str().ok_or(Token("names no key"))?;
        let signature = base64url::decode(signature).ok_or(Token("not a token"))?;
        {
            // Held during a fetch: others who sign in meanwhile wait for the same keys.
            let mut keys = self.keys.lock().await;
            if keys.find(id).is_none() || passed(keys.fetched, now, KEYS_AGE) {
                self.refresh(&mut keys, now).await;
            }
            let key = match keys.find(id) {
                Some(key) => key,
                None if keys.fetched.is_none() => return Err(Refusal::NoKeys),
                None => return Err(Token("signed with an unknown key")),
            };
            RsaPublicKeyComponents { n: &key.n, e: &key.e }
                .verify(&RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &signature)
                .map_err(|_| Token("bad signature"))?;
        }
        let claims = json(claims).ok_or(Token("not a token"))?;
        if claims["aud"] != self.client_id.as_str() {
            return Err(Token("made for another site"));
        }
        if !ISSUERS.iter().any(|&iss| claims["iss"] == iss) {
            return Err(Token("not from Google"));
        }
        if claims["exp"].as_u64().is_none_or(|exp| exp <= now) {
            return Err(Token("expired"));
        }
        match claims["sub"].as_str() {
            Some(sub) if !sub.is_empty() => Ok(sub.to_owned()),
            _ => Err(Token("names no account")),
        }
    }

    /// Fetch the keys unless that was tried a moment ago. On failure the old ones stay.
    async fn refresh(&self, keys: &mut Keys, now: u64) {
        if !passed(keys.tried, now, FETCH_GAP) {
            return;
        }
        keys.tried = Some(now);
        let (tell, told) = oneshot::channel();
        let fetch = self.fetch.clone();
        // Not on the runtime's blocking threads: those two hand out files.
        let thread = std::thread::Builder::new().name("keys".into()).spawn(move || {
            let _ = tell.send(fetch());
        });
        let answer = match thread {
            Ok(_) => told.await.unwrap_or_else(|_| Err("the fetch gave up".into())),
            Err(e) => Err(e.to_string()),
        };
        match answer.and_then(|text| parse_keys(&text).ok_or_else(|| "not a key list".into())) {
            Ok(list) => {
                keys.list = list;
                keys.fetched = Some(now);
            }
            Err(e) => eprintln!("efpc-server: could not fetch Google's keys: {e}"),
        }
    }
}

fn json(part: &str) -> Option<Value> {
    serde_json::from_slice(&base64url::decode(part)?).ok()
}

fn parse_keys(text: &[u8]) -> Option<Vec<Key>> {
    let set: Value = serde_json::from_slice(text).ok()?;
    let part = |key: &Value, name: &str| base64url::decode(key[name].as_str()?);
    let list: Vec<Key> = set["keys"]
        .as_array()?
        .iter()
        .filter(|key| key["kty"] == "RSA")
        .filter_map(|key| Some(Key { id: key["kid"].as_str()?.into(), n: part(key, "n")?, e: part(key, "e")? }))
        .collect();
    (!list.is_empty()).then_some(list)
}

/// Google's key list over HTTPS. HTTP/1.0, so that the answer is never in chunks.
pub fn fetch_keys() -> Result<Vec<u8>, String> {
    // Deprecated for want of post-quantum secrecy; these keys are public, only their source matters.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = ServerName::try_from(HOST).map_err(|e| e.to_string())?;
    let session = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;

    let end = Instant::now() + FETCH_TIME;
    let mut failure = String::from("no address");
    let socket = (HOST, 443)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .find_map(|addr| {
            let left = end.saturating_duration_since(Instant::now()).min(FETCH_TIME / 3);
            let left = left.max(Duration::from_millis(1));
            TcpStream::connect_timeout(&addr, left).map_err(|e| failure = e.to_string()).ok()
        })
        .ok_or(failure)?;
    socket.set_read_timeout(Some(FETCH_TIME / 3)).map_err(|e| e.to_string())?;
    socket.set_write_timeout(Some(FETCH_TIME / 3)).map_err(|e| e.to_string())?;

    let mut stream = rustls::StreamOwned::new(session, socket);
    write!(stream, "GET {PATH} HTTP/1.0\r\nHost: {HOST}\r\nAccept: application/json\r\n\r\n")
        .map_err(|e| e.to_string())?;
    let mut answer = Vec::new();
    let mut part = [0; 4096];
    loop {
        match stream.read(&mut part) {
            Ok(0) => break,
            Ok(n) => answer.extend_from_slice(&part[..n]),
            // Closed without the TLS goodbye: if anything is missing, it is not JSON.
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.to_string()),
        }
        if answer.len() as u64 > KEYS_SIZE || Instant::now() > end {
            return Err("the answer is too long".into());
        }
    }
    let body = answer.windows(4).position(|w| w == b"\r\n\r\n").ok_or("not an HTTP answer")? + 4;
    let status = answer.split(|&b| b == b' ').nth(1).unwrap_or_default();
    if status != b"200" {
        return Err(format!("status {}", String::from_utf8_lossy(status)));
    }
    Ok(answer.split_off(body))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use std::sync::LazyLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub const CLIENT: &str = "123-abc.apps.googleusercontent.com";
    pub const NOW: u64 = 1_800_000_000;

    fn new_pair() -> RsaKeyPair {
        let key = rsa::RsaPrivateKey::new(&mut rand_core::OsRng, 2048).unwrap();
        RsaKeyPair::from_der(key.to_pkcs1_der().unwrap().as_bytes()).unwrap()
    }

    static PAIR: LazyLock<RsaKeyPair> = LazyLock::new(new_pair);
    static OTHER: LazyLock<RsaKeyPair> = LazyLock::new(new_pair);

    fn key_list(id: &str) -> Vec<u8> {
        let public = ring::rsa::PublicKeyComponents::<Vec<u8>>::from(PAIR.public());
        let (n, e) = (base64url::encode(&public.n), base64url::encode(&public.e));
        format!(r#"{{"keys":[{{"kty":"RSA","alg":"RS256","kid":"{id}","n":"{n}","e":"{e}"}}]}}"#).into_bytes()
    }

    fn sign(pair: &RsaKeyPair, header: &str, claims: &str) -> String {
        let signed = format!("{}.{}", base64url::encode(header.as_bytes()), base64url::encode(claims.as_bytes()));
        let mut signature = vec![0; pair.public().modulus_len()];
        let random = ring::rand::SystemRandom::new();
        pair.sign(&RSA_PKCS1_SHA256, &random, signed.as_bytes(), &mut signature).unwrap();
        format!("{signed}.{}", base64url::encode(&signature))
    }

    const HEADER: &str = r#"{"alg":"RS256","kid":"one","typ":"JWT"}"#;

    fn claims(aud: &str, iss: &str, exp: u64) -> String {
        format!(r#"{{"iss":"{iss}","aud":"{aud}","sub":"1234567890","exp":{exp},"email":"x@example.com"}}"#)
    }

    /// A token for `CLIENT`, good until `exp`.
    pub fn good_token(exp: u64) -> String {
        sign(&PAIR, HEADER, &claims(CLIENT, ISSUERS[0], exp))
    }

    /// A verifier that knows the key "one", and how often it fetched.
    pub fn verifier() -> (Verifier, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        let fetch = move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(key_list("one"))
        };
        (Verifier::new(CLIENT.into(), Arc::new(fetch)), count)
    }

    #[tokio::test]
    async fn good_tokens_name_their_account() {
        let (v, count) = verifier();
        for iss in ISSUERS {
            let token = sign(&PAIR, HEADER, &claims(CLIENT, iss, NOW + 10));
            assert_eq!(v.subject(&token, NOW).await, Ok("1234567890".into()));
        }
        assert_eq!(count.load(Ordering::SeqCst), 1, "the keys are kept");
        assert!(v.subject(&good_token(NOW + 2 * KEYS_AGE), NOW + KEYS_AGE).await.is_ok());
        assert_eq!(count.load(Ordering::SeqCst), 2, "but not for ever");
    }

    #[tokio::test]
    async fn bad_tokens_are_refused() {
        let (v, _) = verifier();
        let good = claims(CLIENT, ISSUERS[0], NOW + 10);
        let cases = [
            (sign(&PAIR, HEADER, &claims("other", ISSUERS[0], NOW + 10)), "made for another site"),
            (sign(&PAIR, HEADER, &claims(CLIENT, "https://evil.example", NOW + 10)), "not from Google"),
            (sign(&PAIR, HEADER, &claims(CLIENT, ISSUERS[0], NOW)), "expired"),
            (sign(&PAIR, HEADER, &good.replace("\"exp\"", "\"exq\"")), "expired"),
            (sign(&PAIR, HEADER, &good.replace("1234567890", "")), "names no account"),
            (sign(&OTHER, HEADER, &good), "bad signature"),
            (sign(&PAIR, &HEADER.replace("RS256", "none"), &good), "not signed with RS256"),
            (sign(&PAIR, &HEADER.replace("RS256", "HS256"), &good), "not signed with RS256"),
            (sign(&PAIR, r#"{"alg":"RS256"}"#, &good), "names no key"),
        ];
        for (token, why) in cases {
            assert_eq!(v.subject(&token, NOW).await, Err(Refusal::Token(why)));
        }
        // `alg: none` as it is usually tried, with an empty signature.
        let none = base64url::encode(br#"{"alg":"none","kid":"one"}"#);
        let unsigned = format!("{none}.{}.", base64url::encode(good.as_bytes()));
        assert_eq!(v.subject(&unsigned, NOW).await, Err(Refusal::Token("not signed with RS256")));
        // The good token with other claims, or with its signature cut off.
        let token = sign(&PAIR, HEADER, &good);
        let parts: Vec<&str> = token.split('.').collect();
        let forged = base64url::encode(good.replace("1234567890", "666").as_bytes());
        for bad in [format!("{}.{forged}.{}", parts[0], parts[2]), format!("{}.{}.", parts[0], parts[1])] {
            assert_eq!(v.subject(&bad, NOW).await, Err(Refusal::Token("bad signature")));
        }
        for bad in ["", ".", "..", "a.b.c", "x", &token[..20]] {
            assert!(matches!(v.subject(bad, NOW).await, Err(Refusal::Token(_))), "{bad}");
        }
    }

    #[tokio::test]
    async fn an_unknown_key_is_looked_up_once_a_minute() {
        let (v, count) = verifier();
        let token = sign(&PAIR, &HEADER.replace("one", "two"), &claims(CLIENT, ISSUERS[0], NOW + 1000));
        let unknown = Err(Refusal::Token("signed with an unknown key"));
        for (at, fetches) in [(NOW, 1), (NOW + 1, 1), (NOW + 59, 1), (NOW + 60, 2), (NOW + 61, 2)] {
            assert_eq!(v.subject(&token, at).await, unknown);
            assert_eq!(count.load(Ordering::SeqCst), fetches, "at {at}");
        }
        assert!(v.subject(&good_token(NOW + 1000), NOW + 62).await.is_ok());
    }

    #[tokio::test]
    async fn without_keys_nobody_gets_in() {
        let v = Verifier::new(CLIENT.into(), Arc::new(|| Err("no network (a test)".into())));
        for _ in 0..2 {
            assert_eq!(v.subject(&good_token(NOW + 10), NOW).await, Err(Refusal::NoKeys));
        }
    }

    /// Needs the network: `cargo test -p efpc-server -- --ignored`.
    #[test]
    #[ignore]
    fn googles_real_keys_can_be_fetched() {
        assert!(parse_keys(&fetch_keys().unwrap()).unwrap().iter().all(|k| k.n.len() >= 256));
    }
}
