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

use axum::Router;
use axum::http::{HeaderName, HeaderValue, header};
use axum::routing::get;
use std::net::SocketAddr;
use std::path::PathBuf;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;

const USAGE: &str = "\
efpc-server: static host for Elijah Furrer's Puzzle Collection

USAGE:
    efpc-server [--listen ADDR] [--web DIR]

OPTIONS:
    --listen ADDR   address to listen on        [default: 127.0.0.1:8080, or $EFPC_LISTEN]
    --web DIR       directory holding the site  [default: ./web, or $EFPC_WEB]
    -h, --help      print this help
";

struct Config {
    listen: SocketAddr,
    web: PathBuf,
}

fn config() -> Result<Config, String> {
    let mut listen = std::env::var("EFPC_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let mut web = std::env::var("EFPC_WEB").unwrap_or_else(|_| "web".into());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--listen" => listen = args.next().ok_or("--listen needs an address")?,
            "--web" => web = args.next().ok_or("--web needs a directory")?,
            "-h" | "--help" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument '{other}'\n\n{USAGE}")),
        }
    }
    let listen = listen.parse().map_err(|_| format!("'{listen}' is not an address like 0.0.0.0:8080"))?;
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
    Ok(Config { listen, web })
}

fn app(web: PathBuf) -> Router {
    let files = ServeDir::new(web).precompressed_gzip();
    let set = |name: HeaderName, value: &'static str| {
        SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
    };
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .fallback_service(files)
        // Always revalidate: cheap for the server, and players never run a
        // stale client against a new engine.
        .layer(set(header::CACHE_CONTROL, "no-cache"))
        .layer(set(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(set(header::REFERRER_POLICY, "no-referrer"))
        // Cross-origin isolation, so the client may use shared memory and
        // threads for generation later without a server change.
        .layer(set(HeaderName::from_static("cross-origin-opener-policy"), "same-origin"))
        .layer(set(HeaderName::from_static("cross-origin-embedder-policy"), "require-corp"))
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
    let config = match config() {
        Ok(c) => c,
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
        axum::serve(listener, app(config.web)).with_graceful_shutdown(shutdown()).await
    });
    if let Err(e) = result {
        eprintln!("efpc-server: {e}");
        std::process::exit(1);
    }
}
