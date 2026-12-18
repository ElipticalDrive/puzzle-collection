//! The server of Elijah Furrer's Puzzle Collection.
//!
//! All puzzle work (generation, rules, drawing) happens in the player's
//! browser, in WebAssembly. This process only hands out files, and is built
//! to sit on a very small machine:
//!
//! * one thread, and at most two more for file reads;
//! * files are streamed from disk, never held in memory;
//! * compressed variants (`.gz`) are made at build time by
//!   `cargo xtask dist`, so nothing is compressed per request;
//! * revalidation by modification time, so a returning player costs one
//!   `304 Not Modified` per file.
//!
//! With `--google-client-id` it also keeps players' saved games for them, as
//! plain files (`storage.rs`) behind Google sign-in (`google.rs`) and a cookie
//! of its own (`session.rs`); the routes are in `api.rs`.

mod api;
mod base64url;
mod google;
mod session;
mod storage;

use api::SignIn;
use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;

const USAGE: &str = "\
efpc-server: host for Elijah Furrer's Puzzle Collection

USAGE:
    efpc-server [--listen ADDR] [--web DIR] [--google-client-id ID [--data DIR] [--data-cap BYTES]]

OPTIONS:
    --listen ADDR           address to listen on        [default: 127.0.0.1:8080, or $EFPC_LISTEN]
    --web DIR               directory holding the site  [default: ./web, or $EFPC_WEB]
    --google-client-id ID   let players sign in with Google and keep their progress here
                                                        [default: off, or $EFPC_GOOGLE_CLIENT_ID]
    --data DIR              where their progress goes   [default: ./data, or $EFPC_DATA]
    --data-cap BYTES        the most it may take up     [default: 1000000000, or $EFPC_DATA_CAP]
    --test-login            for trying sign-in out: anyone on this machine may sign in as a
                            test player; only with a loopback --listen address
    -h, --help              print this help
";

struct Config {
    listen: SocketAddr,
    web: PathBuf,
    google_client_id: Option<String>,
    test_login: bool,
    data: PathBuf,
    data_cap: u64,
}

fn config() -> Result<Config, String> {
    let env = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.into());
    let mut listen = env("EFPC_LISTEN", "127.0.0.1:8080");
    let mut web = env("EFPC_WEB", "web");
    let mut client_id = env("EFPC_GOOGLE_CLIENT_ID", "");
    let mut data = env("EFPC_DATA", "data");
    let mut data_cap = env("EFPC_DATA_CAP", "1000000000");
    let mut test_login = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--listen" => listen = args.next().ok_or("--listen needs an address")?,
            "--web" => web = args.next().ok_or("--web needs a directory")?,
            "--google-client-id" => client_id = args.next().ok_or("--google-client-id needs an id")?,
            "--data" => data = args.next().ok_or("--data needs a directory")?,
            "--data-cap" => data_cap = args.next().ok_or("--data-cap needs a number of bytes")?,
            "--test-login" => test_login = true,
            "-h" | "--help" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument '{other}'\n\n{USAGE}")),
        }
    }
    let listen: SocketAddr = listen.parse().map_err(|_| format!("'{listen}' is not an address like 0.0.0.0:8080"))?;
    if test_login && !listen.ip().is_loopback() {
        return Err(format!("--test-login lets anyone in, so it needs a loopback address, not {listen}"));
    }
    if !client_id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)) {
        return Err(format!("'{client_id}' is not an id like 123-abc.apps.googleusercontent.com"));
    }
    let data_cap = data_cap.parse().map_err(|_| format!("'{data_cap}' is not a number of bytes"))?;
    let web = PathBuf::from(web);
    if !web.join("index.html").is_file() {
        return Err(format!(
            "no index.html in '{}': build the site with `cargo xtask web` (or `cargo xtask dist`), \
             or point --web at it",
            web.display()
        ));
    }
    if !web.join("pkg/efpc.wasm").is_file() {
        eprintln!("warning: {}/pkg/efpc.wasm is missing; run `cargo xtask web`", web.display());
    }
    let google_client_id = (!client_id.is_empty()).then_some(client_id);
    Ok(Config { listen, web, google_client_id, test_login, data: PathBuf::from(data), data_cap })
}

/// What sign-in needs, opened and ready; None if it is not asked for.
fn sign_in(config: &Config) -> Result<Option<Arc<SignIn>>, String> {
    if config.google_client_id.is_none() && !config.test_login {
        return Ok(None);
    }
    let failed = |path: &std::path::Path| {
        let path = path.display().to_string();
        move |e: std::io::Error| format!("{path}: {e}")
    };
    let (saves, secret) = (config.data.join("saves"), config.data.join("secret"));
    let storage = storage::Storage::open(saves.clone(), config.data_cap).map_err(failed(&saves))?;
    let sessions = session::Sessions::open(&secret).map_err(failed(&secret))?;
    let verifier = |id: &String| google::Verifier::new(id.clone(), Arc::new(google::fetch_keys));
    let google = config.google_client_id.as_ref().map(verifier);
    Ok(Some(Arc::new(SignIn { google, test: config.test_login, sessions, storage })))
}

/// Google's sign-in button opens a window that must be able to answer, and frames a page that does
/// not opt in to isolation. Only the sign-in page allows that; the game's page stays isolated and
/// never loads anything of Google's.
async fn loosen_sign_in_page(request: Request, next: Next) -> Response {
    let sign_in = request.uri().path() == "/signin.html";
    let mut response = next.run(request).await;
    if sign_in {
        let headers = response.headers_mut();
        headers.insert(OPENER_POLICY, HeaderValue::from_static("same-origin-allow-popups"));
        headers.insert(EMBEDDER_POLICY, HeaderValue::from_static("unsafe-none"));
        headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer-when-downgrade"));
    }
    response
}

const OPENER_POLICY: HeaderName = HeaderName::from_static("cross-origin-opener-policy");
const EMBEDDER_POLICY: HeaderName = HeaderName::from_static("cross-origin-embedder-policy");

fn app(web: PathBuf, sign_in: Option<Arc<SignIn>>) -> Router {
    let files = ServeDir::new(web).precompressed_gzip();
    let set = |name: HeaderName, value: &'static str| {
        SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
    };
    let has_sign_in = sign_in.is_some();
    let router = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .merge(api::routes(sign_in))
        .fallback_service(files)
        // Always revalidate: cheap for the server, and players never run a
        // stale client against a new engine.
        .layer(set(header::CACHE_CONTROL, "no-cache"))
        .layer(set(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(set(header::REFERRER_POLICY, "no-referrer"))
        // Cross-origin isolation, so the client may use shared memory and
        // threads for generation later without a server change.
        .layer(set(OPENER_POLICY, "same-origin"))
        .layer(set(EMBEDDER_POLICY, "require-corp"));
    if has_sign_in { router.layer(middleware::from_fn(loosen_sign_in_page)) } else { router }
}

async fn shutdown() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
        tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    let _ = ctrl_c.await;
}

fn main() {
    let opened = config().and_then(|c| sign_in(&c).map(|s| (c, s)));
    let (config, sign_in) = match opened {
        Ok(ready) => ready,
        Err(e) => {
            eprintln!("efpc-server: {e}");
            std::process::exit(2);
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(2)
        .thread_stack_size(256 * 1024)
        .build()
        .expect("runtime");
    let result: std::io::Result<()> = runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind(config.listen).await?;
        println!("Elijah Furrer's Puzzle Collection: http://{}", listener.local_addr()?);
        axum::serve(listener, app(config.web, sign_in)).with_graceful_shutdown(shutdown()).await
    });
    if let Err(e) = result {
        eprintln!("efpc-server: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::StatusCode;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tower::ServiceExt;

    /// A directory of a test's own, gone when the test is.
    pub struct Temp(pub PathBuf);

    impl Temp {
        pub fn new() -> Self {
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let name = format!("efpc-test-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir(&dir).unwrap();
            Temp(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const HERE: &str = "http://127.0.0.1:8080";
    const SITE: &str = "https://puzzles.example";

    struct Server {
        app: Router,
        dir: Temp,
    }

    /// A site with sign-in by tokens of `google::tests` and by the test player.
    fn server() -> Server {
        let dir = Temp::new();
        std::fs::write(dir.0.join("signin.html"), "in").unwrap();
        std::fs::write(dir.0.join("index.html"), "game").unwrap();
        let sign_in = SignIn {
            google: Some(google::tests::verifier().0),
            test: true,
            sessions: session::Sessions::open(&dir.0.join("secret")).unwrap(),
            storage: storage::Storage::open(dir.0.join("saves"), 1 << 30).unwrap(),
        };
        Server { app: app(dir.0.clone(), Some(Arc::new(sign_in))), dir }
    }

    type Head<'a> = &'a [(&'a str, &'a str)];

    async fn ask(app: &Router, method: &str, path: &str, head: Head<'_>, body: Vec<u8>) -> Response {
        let mut request = Request::builder().method(method).uri(path);
        for (name, value) in head {
            request = request.header(*name, *value);
        }
        app.clone().oneshot(request.body(Body::from(body)).unwrap()).await.unwrap()
    }

    async fn text(response: Response) -> String {
        String::from_utf8(to_bytes(response.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap()
    }

    fn set_cookie(response: &Response) -> &str {
        response.headers()[header::SET_COOKIE].to_str().unwrap()
    }

    impl Server {
        async fn sign_in(&self, token: &str, origin: &str) -> Response {
            ask(&self.app, "POST", "/api/session", &[("x-efpc", "1"), ("origin", origin)], token.into()).await
        }

        /// The cookie of the test player.
        async fn player(&self) -> String {
            let response = self.sign_in("test", HERE).await;
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
            set_cookie(&response).split(';').next().unwrap().to_owned()
        }

        async fn put(&self, cookie: &str, id: &str, at: &str, replaces: &str, save: Vec<u8>) -> Response {
            let head = [
                ("x-efpc", "1"),
                ("cookie", cookie),
                ("x-efpc-at", at),
                ("x-efpc-open", "1"),
                ("x-efpc-replaces", replaces),
            ];
            ask(&self.app, "PUT", &format!("/api/saves/{id}"), &head, save).await
        }
    }

    #[tokio::test]
    async fn without_sign_in_only_config_exists() {
        let dir = Temp::new();
        let app = app(dir.0.clone(), None);
        let config = ask(&app, "GET", "/api/config", &[], vec![]).await;
        assert_eq!(text(config).await, r#"{"signIn":false}"#);
        for path in ["/api/saves", "/api/saves/map", "/api/session", "/api/", "/api"] {
            assert_eq!(ask(&app, "GET", path, &[], vec![]).await.status(), StatusCode::NOT_FOUND, "{path}");
            for method in ["POST", "PUT", "DELETE"] {
                let status = ask(&app, method, path, &[("x-efpc", "1")], vec![]).await.status();
                assert!([StatusCode::NOT_FOUND, StatusCode::METHOD_NOT_ALLOWED].contains(&status), "{method} {path}");
            }
        }
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0, "nothing is written");
    }

    #[tokio::test]
    async fn a_google_token_becomes_a_cookie() {
        let s = server();
        let exp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let response = s.sign_in(&google::tests::good_token(exp + 100), SITE).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let cookie = set_cookie(&response);
        for part in ["; HttpOnly", "; SameSite=Strict", "; Secure"] {
            assert!(cookie.contains(part), "{cookie}");
        }
        assert!(!cookie.contains("1234567890"));
        let cookie = cookie.split(';').next().unwrap();
        assert_eq!(s.put(cookie, "map", "5", "0", b"x".to_vec()).await.status(), StatusCode::NO_CONTENT);
        let config = text(ask(&s.app, "GET", "/api/config", &[("cookie", cookie)], vec![]).await).await;
        assert!(config.contains(&format!(r#""clientId":"{}""#, google::tests::CLIENT)), "{config}");
        assert!(!config.contains(r#""account":null"#), "{config}");

        for bad in [google::tests::good_token(exp - 100), "junk".into(), String::new()] {
            assert_eq!(s.sign_in(&bad, SITE).await.status(), StatusCode::UNAUTHORIZED);
        }
        assert_eq!(s.sign_in(&"x".repeat(9000), SITE).await.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn the_test_player_is_local() {
        let s = server();
        assert!(!set_cookie(&s.sign_in("test", HERE).await).contains("Secure"));
        assert!(!set_cookie(&s.sign_in("test", "http://localhost").await).contains("Secure"));
        for origin in [SITE, "http://localhost.example", "http://127.0.0.1.example:80", "https://localhost", ""] {
            assert_eq!(s.sign_in("test", origin).await.status(), StatusCode::UNAUTHORIZED, "{origin}");
        }
    }

    #[tokio::test]
    async fn saves_travel_and_conflicts_are_told() {
        let s = server();
        let cookie = s.player().await;
        let mine: Head = &[("cookie", &cookie), ("x-efpc", "1")];
        assert_eq!(s.put(&cookie, "map", "100", "0", b"one".to_vec()).await.status(), StatusCode::NO_CONTENT);
        let list = text(ask(&s.app, "GET", "/api/saves", mine, vec![]).await).await;
        assert_eq!(list, r#"[{"id":"map","size":3,"at":100,"open":true}]"#);

        let conflict = s.put(&cookie, "map", "200", "50", b"two".to_vec()).await;
        assert_eq!(conflict.status(), StatusCode::CONFLICT);
        assert_eq!(conflict.headers()["x-efpc-at"], "100");
        let got = ask(&s.app, "GET", "/api/saves/map", mine, vec![]).await;
        assert_eq!(
            (&got.headers()["x-efpc-at"], &got.headers()["x-efpc-open"]),
            (&"100".parse().unwrap(), &"1".parse().unwrap())
        );
        assert_eq!(got.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(text(got).await, "one");
        let same = ask(&s.app, "GET", "/api/saves/map?not=100", mine, vec![]).await;
        assert_eq!(same.status(), StatusCode::NOT_MODIFIED);

        assert_eq!(ask(&s.app, "DELETE", "/api/saves/map", mine, vec![]).await.status(), StatusCode::NO_CONTENT);
        assert_eq!(ask(&s.app, "GET", "/api/saves/map", mine, vec![]).await.status(), StatusCode::NOT_FOUND);
        s.put(&cookie, "map", "300", "0", b"x".to_vec()).await;
        assert_eq!(ask(&s.app, "DELETE", "/api/saves", mine, vec![]).await.status(), StatusCode::NO_CONTENT);
        assert_eq!(std::fs::read_dir(s.dir.0.join("saves")).unwrap().count(), 0);
        let out = ask(&s.app, "DELETE", "/api/session", mine, vec![]).await;
        assert!(set_cookie(&out).starts_with("efpc=;") && set_cookie(&out).contains("Max-Age=0"));
    }

    #[tokio::test]
    async fn strangers_and_bad_requests_are_refused() {
        let s = server();
        let cookie = s.player().await;
        let forged = format!("{}x", cookie);
        for bad in ["", "efpc=", "efpc=a.b.c", &forged, &cookie.replace("efpc=", "other=")] {
            assert_eq!(s.put(bad, "map", "1", "0", vec![1]).await.status(), StatusCode::UNAUTHORIZED, "{bad}");
            for path in ["/api/saves", "/api/saves/map"] {
                let status = ask(&s.app, "GET", path, &[("cookie", bad)], vec![]).await.status();
                assert_eq!(status, StatusCode::UNAUTHORIZED);
            }
        }
        // Another site's page can send the cookie's owner here, but not the header.
        for (method, path) in [("DELETE", "/api/saves"), ("PUT", "/api/saves/map"), ("POST", "/api/session")] {
            let status = ask(&s.app, method, path, &[("cookie", &cookie)], vec![]).await.status();
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
        }
        for id in ["..%2Fx", "%2E%2E", "Map", "a.b", "a%00", "m1", &"z".repeat(33)] {
            assert_eq!(s.put(&cookie, id, "1", "0", vec![1]).await.status(), StatusCode::BAD_REQUEST, "{id}");
        }
        // No route at all: the file service, which takes no writes.
        assert!(s.put(&cookie, "../x", "1", "0", vec![1]).await.status().is_client_error());
        for (at, replaces) in [("", "0"), ("0", "0"), ("x", "0"), ("-1", "0"), ("1", "x"), ("9007199254740993", "0")] {
            let status = s.put(&cookie, "map", at, replaces, vec![1]).await.status();
            assert_eq!(status, StatusCode::BAD_REQUEST, "{at} {replaces}");
        }
        let long = s.put(&cookie, "map", "1", "0", vec![1; storage::SAVE_MAX + 1]).await;
        assert_eq!(long.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(std::fs::read_dir(s.dir.0.join("saves")).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn a_body_of_unknown_length_is_cut_off() {
        use axum::body::Bytes;
        /// 64 KB at a time, without end or announcement.
        struct Endless;
        impl axum::body::HttpBody for Endless {
            type Data = Bytes;
            type Error = std::io::Error;
            fn poll_frame(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
                std::task::Poll::Ready(Some(Ok(http_body::Frame::data(Bytes::from_static(&[0; 65536])))))
            }
        }
        let s = server();
        let cookie = s.player().await;
        let request = Request::put("/api/saves/map")
            .header("x-efpc", "1")
            .header("cookie", &cookie)
            .header("x-efpc-at", "1")
            .header("x-efpc-open", "1")
            .header("x-efpc-replaces", "0")
            .body(Body::new(Endless))
            .unwrap();
        assert_eq!(s.app.clone().oneshot(request).await.unwrap().status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn too_many_writes_must_wait() {
        let s = server();
        let cookie = s.player().await;
        // Twice a minute's share: wherever the minute turns, some are refused.
        let mut refused = 0;
        for i in 1..=2 * storage::WRITES_MAX + 1 {
            let response = s.put(&cookie, "map", &i.to_string(), &(i - 1).to_string(), vec![1]).await;
            if response.status() == StatusCode::TOO_MANY_REQUESTS {
                assert_eq!(response.headers()[header::RETRY_AFTER], "60");
                refused += 1;
            }
        }
        assert!(refused > 0);
    }

    #[tokio::test]
    async fn only_the_sign_in_page_is_open_to_google() {
        let s = server();
        for (path, opener, embedder) in
            [("/signin.html", "same-origin-allow-popups", "unsafe-none"), ("/", "same-origin", "require-corp")]
        {
            let response = ask(&s.app, "GET", path, &[], vec![]).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()[&OPENER_POLICY], opener);
            assert_eq!(response.headers()[&EMBEDDER_POLICY], embedder);
        }
    }
}
