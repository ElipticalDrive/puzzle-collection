//! Build tasks: `cargo xtask <task>`.
//!
//!   web    build the WebAssembly engine into web/pkg/ (add --debug for a fast build)
//!   run    `web`, then run the server on the source tree (arguments are passed on)
//!   dist   a deployable ./dist: the server binary and the site with
//!          precompressed files
//!   pages  ./target/pages: the site alone, for a static host that reads a
//!          `_headers` file (Cloudflare Pages)

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, exit};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn cargo(args: &[&str]) {
    let status = Command::new(env!("CARGO")).current_dir(root()).args(args).status().expect("cargo runs");
    if !status.success() {
        exit(status.code().unwrap_or(1));
    }
}

fn web(release: bool) {
    let mut args = vec!["build", "--package", "efpc-wasm", "--lib", "--target", "wasm32-unknown-unknown"];
    if release {
        args.push("--release");
    }
    cargo(&args);
    let built = root()
        .join("target/wasm32-unknown-unknown")
        .join(if release { "release" } else { "debug" })
        .join("efpc_wasm.wasm");
    let pkg = root().join("web/pkg");
    fs::create_dir_all(&pkg).expect("web/pkg");
    fs::copy(&built, pkg.join("efpc.wasm")).unwrap_or_else(|e| panic!("copy {}: {e}", built.display()));
    let size = fs::metadata(pkg.join("efpc.wasm")).map(|m| m.len()).unwrap_or(0);
    println!("web/pkg/efpc.wasm: {} KiB", size / 1024);
}

fn copy_tree(from: &Path, to: &Path, files: &mut Vec<PathBuf>) {
    fs::create_dir_all(to).expect("create directory");
    for entry in fs::read_dir(from).expect("read directory") {
        let entry = entry.expect("directory entry");
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if src.is_dir() {
            copy_tree(&src, &dst, files);
        } else {
            fs::copy(&src, &dst).expect("copy file");
            files.push(dst);
        }
    }
}

fn dist() {
    web(true);
    cargo(&["build", "--package", "efpc-server", "--release"]);
    let dist = root().join("dist");
    let _ = fs::remove_dir_all(&dist);
    let mut files = Vec::new();
    copy_tree(&root().join("web"), &dist.join("web"), &mut files);
    for file in &files {
        let data = fs::read(file).expect("read file");
        let mut gz_name = file.clone().into_os_string();
        gz_name.push(".gz");
        let mut gz =
            flate2::write::GzEncoder::new(fs::File::create(&gz_name).expect("create .gz"), flate2::Compression::best());
        gz.write_all(&data).expect("compress");
        gz.finish().expect("compress");
    }
    let exe = if cfg!(windows) { "efpc-server.exe" } else { "efpc-server" };
    fs::copy(root().join("target/release").join(exe), dist.join(exe)).expect("copy server");
    println!("dist/ is ready: copy it to the server and run `./{exe} --listen 0.0.0.0:8080` inside it");
}

/// The headers `efpc-server` sends, in the form static hosts read.
const HEADERS: &str = "/*
  Cache-Control: no-cache
  X-Content-Type-Options: nosniff
  Referrer-Policy: no-referrer
  Cross-Origin-Opener-Policy: same-origin
  Cross-Origin-Embedder-Policy: require-corp
";

fn pages() {
    web(true);
    let out = root().join("target/pages");
    let _ = fs::remove_dir_all(&out);
    copy_tree(&root().join("web"), &out, &mut Vec::new());
    // No server part there: the sign-in page would lead nowhere.
    for name in ["signin.html", "signin.js"] {
        let _ = fs::remove_file(out.join(name));
    }
    fs::write(out.join("_headers"), HEADERS).expect("write _headers");
    // With a 404 page of its own the host answers unknown addresses (api/config) with 404,
    // not with the index page.
    fs::write(
        out.join("404.html"),
        "<!doctype html><title>Not found</title><p>Not found. <a href=\"./\">The puzzles</a>\n",
    )
    .expect("write 404.html");
    println!("target/pages is ready: upload that directory to the static host");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("web") => web(!args.iter().any(|a| a == "--debug")),
        Some("run") => {
            web(true);
            let mut run = vec!["run", "--release", "--package", "efpc-server", "--"];
            run.extend(args[1..].iter().map(String::as_str));
            cargo(&run);
        }
        Some("dist") => dist(),
        Some("pages") => pages(),
        _ => {
            eprintln!("usage: cargo xtask <web [--debug] | run [server arguments] | dist | pages>");
            exit(2);
        }
    }
}
