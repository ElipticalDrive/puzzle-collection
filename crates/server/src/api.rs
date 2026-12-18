//! `/api/`: sign-in and saves. Without sign-in only `/api/config` exists.
//!
//! ```text
//! GET    /api/config      whether there is sign-in, and whether this visitor is signed in
//! POST   /api/session     sign in: the body is a Google ID token (or "test", see --test-login)
//! DELETE /api/session     sign out
//! GET    /api/saves       [{"id", "size", "at", "open"}]
//! DELETE /api/saves       delete the account's directory
//! GET    /api/saves/ID    the save; x-efpc-at and x-efpc-open describe it. 304 if it is the one of ?not=TIME
//! PUT    /api/saves/ID    store one: x-efpc-at, x-efpc-open, x-efpc-replaces (the time of the
//!                         save it replaces, 0 for none); 409 and x-efpc-at if another is stored
//! DELETE /api/saves/ID
//! ```
//!
//! Whatever changes something must carry an `x-efpc` header: a page of another
//! site cannot send one without asking first, and is never told yes.

use crate::google::{self, Verifier};
use crate::session::{self, Sessions};
use crate::storage::{self, SAVE_MAX, Stamp, Storage};
use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Path, RawQuery, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use std::io;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A token is about 1 KB.
const TOKEN_MAX: usize = 8 * 1024;
/// A body must be here in this time.
const BODY_TIME: Duration = Duration::from_secs(30);
/// The largest time a browser can name exactly.
const AT_MAX: u64 = 1 << 53;

const GUARD: HeaderName = HeaderName::from_static("x-efpc");
const AT: HeaderName = HeaderName::from_static("x-efpc-at");
const OPEN: HeaderName = HeaderName::from_static("x-efpc-open");
const REPLACES: HeaderName = HeaderName::from_static("x-efpc-replaces");

/// What sign-in needs.
pub struct SignIn {
    /// None with `--test-login` alone.
    pub google: Option<Verifier>,
    /// Anyone on this machine may sign in as the test player.
    pub test: bool,
    pub sessions: Sessions,
    pub storage: Storage,
}

type Api = State<Arc<SignIn>>;

pub fn routes(sign_in: Option<Arc<SignIn>>) -> Router {
    let routes = match sign_in {
        None => Router::new().route("/api/config", get(|| async { json(r#"{"signIn":false}"#.into()) })),
        Some(state) => Router::new()
            .route("/api/config", get(config))
            .route("/api/session", axum::routing::post(sign_in_with).delete(sign_out))
            .route("/api/saves", get(list).delete(delete_all))
            .route("/api/saves/{id}", put(store).get(load).delete(delete))
            .with_state(state),
    };
    routes.layer(middleware::from_fn(guard))
}

/// Refuses changes asked for by other sites, and keeps every answer out of caches.
async fn guard(request: Request, next: Next) -> Response {
    let changes = !request.method().is_safe();
    let mut response = if changes && !request.headers().contains_key(GUARD) {
        say(StatusCode::FORBIDDEN, "the x-efpc header is missing")
    } else {
        next.run(request).await
    };
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn say(status: StatusCode, text: &'static str) -> Response {
    (status, text).into_response()
}

fn json(text: String) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], text).into_response()
}

fn disk(e: io::Error) -> Response {
    eprintln!("efpc-server: saves: {e}");
    say(StatusCode::INTERNAL_SERVER_ERROR, "the server could not use its disk")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Run on the file threads, so that a slow disk does not hold up the one that serves.
async fn on_disk<T: Send + 'static>(
    api: &Arc<SignIn>,
    work: impl FnOnce(&Storage) -> T + Send + 'static,
) -> Result<T, Response> {
    let api = api.clone();
    let done = tokio::task::spawn_blocking(move || work(&api.storage)).await;
    done.map_err(|_| say(StatusCode::INTERNAL_SERVER_ERROR, "the server stumbled"))
}

/// The body, read only up to `limit`.
async fn read(headers: &HeaderMap, body: Body, limit: usize) -> Result<Bytes, Response> {
    let too_long = || say(StatusCode::PAYLOAD_TOO_LARGE, "too large");
    if number(headers, header::CONTENT_LENGTH).is_some_and(|n| n > limit as u64) {
        return Err(too_long());
    }
    match tokio::time::timeout(BODY_TIME, to_bytes(body, limit)).await {
        Ok(read) => read.map_err(|_| too_long()),
        Err(_) => Err(say(StatusCode::REQUEST_TIMEOUT, "too slow")),
    }
}

fn number(headers: &HeaderMap, name: HeaderName) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.parse().ok()
}

// ---------------------------------------------------------------- session

/// The cookie's attributes. `Secure` unless the page itself is plain http on this machine: the
/// browser says so in `Origin`, which a proxy in front does not change.
fn cookie(headers: &HeaderMap, value: &str, life: u64) -> HeaderValue {
    let secure = if from_loopback(headers) { "" } else { "; Secure" };
    let text = format!("efpc={value}; Path=/; Max-Age={life}; HttpOnly; SameSite=Strict{secure}");
    HeaderValue::from_str(&text).expect("a cookie of plain characters")
}

fn from_loopback(headers: &HeaderMap) -> bool {
    let origin = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()).unwrap_or_default();
    let Some(host) = origin.strip_prefix("http://") else { return false };
    ["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .any(|h| host.strip_prefix(h).is_some_and(|rest| rest.is_empty() || rest.starts_with(':')))
}

/// The account signed in and when its cookie expires.
fn visitor(api: &SignIn, headers: &HeaderMap) -> Option<(String, u64)> {
    let now = now();
    let lines = headers.get_all(header::COOKIE).iter().filter_map(|line| line.to_str().ok());
    lines
        .flat_map(|line| line.split(';'))
        .filter_map(|pair| pair.trim().strip_prefix("efpc="))
        .find_map(|value| api.sessions.check(value, now))
}

fn account(api: &SignIn, headers: &HeaderMap) -> Result<String, Response> {
    let signed_in = visitor(api, headers).map(|(account, _)| account);
    signed_in.ok_or_else(|| say(StatusCode::UNAUTHORIZED, "not signed in"))
}

/// `account` is the start of the directory's name: enough for a browser to notice another player.
async fn config(State(api): Api, headers: HeaderMap) -> Response {
    let client = api.google.as_ref().map_or("null".into(), |g| format!("\"{}\"", g.client_id()));
    let account = visitor(&api, &headers).map_or("null".into(), |(account, _)| format!("\"{}\"", &account[..8]));
    json(format!(
        r#"{{"signIn":true,"clientId":{client},"test":{},"account":{account},"saveMax":{SAVE_MAX}}}"#,
        api.test
    ))
}

async fn sign_in_with(State(api): Api, headers: HeaderMap, body: Body) -> Result<Response, Response> {
    let body = read(&headers, body, TOKEN_MAX).await?;
    let refuse = |why| say(StatusCode::UNAUTHORIZED, why);
    let token = std::str::from_utf8(&body).map_err(|_| refuse("not a token"))?;
    let account = if api.test && token == "test" {
        // Through a proxy this machine's address may be open to all: the page must be here too.
        if !from_loopback(&headers) {
            return Err(refuse("the test player lives on this machine only"));
        }
        session::account_of("test", "player")
    } else {
        let google = api.google.as_ref().ok_or_else(|| refuse("no Google sign-in here"))?;
        let subject = google.subject(token, now()).await.map_err(|e| match e {
            google::Refusal::Token(why) => refuse(why),
            google::Refusal::NoKeys => {
                say(StatusCode::SERVICE_UNAVAILABLE, "Google could not be asked; try again in a minute")
            }
        })?;
        session::account_of("google", &subject)
    };
    let cookie = cookie(&headers, &api.sessions.issue(&account, now()), session::LIFE);
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response())
}

async fn sign_out(headers: HeaderMap) -> Response {
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie(&headers, "", 0))]).into_response()
}

// ------------------------------------------------------------------ saves

fn checked(id: String) -> Result<String, Response> {
    if storage::is_id(&id) { Ok(id) } else { Err(say(StatusCode::BAD_REQUEST, "not a puzzle's id")) }
}

fn may_write(api: &SignIn, account: &str) -> Result<(), Response> {
    if api.storage.may_write(account, now()) {
        return Ok(());
    }
    let wait = [(header::RETRY_AFTER, "60")];
    Err((StatusCode::TOO_MANY_REQUESTS, wait, "too many writes; wait a minute").into_response())
}

async fn list(State(api): Api, headers: HeaderMap) -> Result<Response, Response> {
    let account = account(&api, &headers)?;
    let entries = on_disk(&api, move |s| s.list(&account)).await?.map_err(disk)?;
    let each = |e: &storage::Entry| {
        format!(r#"{{"id":"{}","size":{},"at":{},"open":{}}}"#, e.id, e.size, e.stamp.at, e.stamp.open)
    };
    Ok(json(format!("[{}]", entries.iter().map(each).collect::<Vec<_>>().join(","))))
}

fn described(stamp: Stamp) -> [(HeaderName, HeaderValue); 2] {
    [(AT, stamp.at.into()), (OPEN, (stamp.open as u16).into())]
}

async fn load(
    State(api): Api,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let account = account(&api, &headers)?;
    let id = checked(id)?;
    let known = query.as_deref().and_then(|q| q.strip_prefix("not=")).and_then(|at| at.parse().ok());
    let found = on_disk(&api, move |s| s.get(&account, &id)).await?.map_err(disk)?;
    let (stamp, save) = found.ok_or_else(|| say(StatusCode::NOT_FOUND, "no such save"))?;
    if known == Some(stamp.at) {
        return Ok((StatusCode::NOT_MODIFIED, described(stamp)).into_response());
    }
    Ok((described(stamp), [(header::CONTENT_TYPE, "application/octet-stream")], save).into_response())
}

async fn store(State(api): Api, Path(id): Path<String>, headers: HeaderMap, body: Body) -> Result<Response, Response> {
    let (account, expiry) = visitor(&api, &headers).ok_or_else(|| say(StatusCode::UNAUTHORIZED, "not signed in"))?;
    let id = checked(id)?;
    may_write(&api, &account)?;
    let wrong = || say(StatusCode::BAD_REQUEST, "x-efpc-at, x-efpc-open and x-efpc-replaces must be numbers");
    let at = number(&headers, AT).filter(|&at| at > 0 && at <= AT_MAX).ok_or_else(wrong)?;
    let open = number(&headers, OPEN).ok_or_else(wrong)? != 0;
    let replaces = number(&headers, REPLACES).ok_or_else(wrong)?;
    let save = read(&headers, body, SAVE_MAX).await?;

    let name = account.clone();
    let done = on_disk(&api, move |s| s.put(&name, &id, Stamp { at, open }, replaces, &save)).await?;
    done.map_err(|e| match e {
        storage::Refusal::Conflict(at) => (StatusCode::CONFLICT, [(AT, at)], "another save is stored").into_response(),
        storage::Refusal::Full(why) => say(StatusCode::PAYLOAD_TOO_LARGE, why),
        storage::Refusal::Disk(e) => disk(e),
    })?;
    let mut response = StatusCode::NO_CONTENT.into_response();
    if expiry < now() + session::LIFE / 2 {
        let renewed = cookie(&headers, &api.sessions.issue(&account, now()), session::LIFE);
        response.headers_mut().insert(header::SET_COOKIE, renewed);
    }
    Ok(response)
}

async fn delete(State(api): Api, Path(id): Path<String>, headers: HeaderMap) -> Result<StatusCode, Response> {
    let account = account(&api, &headers)?;
    let id = checked(id)?;
    may_write(&api, &account)?;
    on_disk(&api, move |s| s.delete(&account, &id)).await?.map_err(disk)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Not counted among the writes: nobody is to be told to wait for this.
async fn delete_all(State(api): Api, headers: HeaderMap) -> Result<StatusCode, Response> {
    let account = account(&api, &headers)?;
    on_disk(&api, move |s| s.delete_all(&account)).await?.map_err(disk)?;
    Ok(StatusCode::NO_CONTENT)
}
