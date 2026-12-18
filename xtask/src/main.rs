//! Build tasks: `cargo xtask <task>`.
//!
//!   web    build the WebAssembly engine into web/pkg/ (add --debug for a fast build)
//!   run    `web`, then run the server on the source tree (arguments are passed on)
//!   dist   a deployable ./dist: the server binary and the site, stamped
//!          with a version and with precompressed files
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

/// The server's sign-in page and its script. They are no part of the version the browser keeps:
/// they are of no use without the server, and the page loads Google's script under headers of its
/// own (not cross-origin isolated), so it is always asked of the server.
const SIGN_IN: [&str; 2] = ["signin.html", "signin.js"];

/// The site of `web` as `efpc-server` hands it out, in `out`: stamped, then each file also
/// compressed, so that the compressed copies hold the stamped text.
fn server_site(web: &Path, out: &Path) {
    let mut files = Vec::new();
    copy_tree(web, out, &mut files);
    let kept: Vec<PathBuf> = files.iter().filter(|f| !SIGN_IN.iter().any(|n| **f == out.join(n))).cloned().collect();
    stamp(out, &kept);
    for file in &files {
        let data = fs::read(file).expect("read file");
        let mut gz_name = file.clone().into_os_string();
        gz_name.push(".gz");
        let mut gz =
            flate2::write::GzEncoder::new(fs::File::create(&gz_name).expect("create .gz"), flate2::Compression::best());
        gz.write_all(&data).expect("compress");
        gz.finish().expect("compress");
    }
}

fn dist() {
    web(true);
    cargo(&["build", "--package", "efpc-server", "--release"]);
    let dist = root().join("dist");
    let _ = fs::remove_dir_all(&dist);
    server_site(&root().join("web"), &dist.join("web"));
    let exe = if cfg!(windows) { "efpc-server.exe" } else { "efpc-server" };
    fs::copy(root().join("target/release").join(exe), dist.join(exe)).expect("copy server");
    println!("dist/ is ready: copy it to the server and run `./{exe} --listen 0.0.0.0:8080` inside it");
}

/// Makes the site in `dir` one version: a name worked out from all of `files`, written into the
/// index (the page then registers the service worker) and, with the list of the files, into
/// `sw.js`, which keeps that version whole and moves to the next one whole (web/update.js).
fn stamp(dir: &Path, files: &[PathBuf]) {
    let mut names: Vec<String> = files
        .iter()
        .map(|f| f.strip_prefix(dir).expect("a file of the site").to_string_lossy().replace('\\', "/"))
        .collect();
    names.sort();
    // FNV-1a over names and contents.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes.iter().chain(&[0]) {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for name in &names {
        feed(name.as_bytes());
        feed(&fs::read(dir.join(name)).expect("read file"));
    }
    let version = format!("{hash:016x}");
    let fill = |name: &str, from: &str, to: &str| {
        let text = fs::read_to_string(dir.join(name)).expect("read file");
        assert!(text.contains(from), "{name} has no `{from}`");
        fs::write(dir.join(name), text.replacen(from, to, 1)).expect("write file");
    };
    let list: Vec<String> = names.iter().filter(|n| *n != "sw.js").map(|n| format!("'{n}'")).collect();
    fill("sw.js", "const VERSION = 'dev';", &format!("const VERSION = '{version}';"));
    fill("sw.js", "const FILES = [];", &format!("const FILES = [{}];", list.join(", ")));
    let charset = "<meta charset=\"utf-8\">";
    fill("index.html", charset, &format!("{charset}\n  <meta name=\"efpc-version\" content=\"{version}\">"));
    println!("version {version}: {} files", list.len());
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
    let mut files = Vec::new();
    copy_tree(&root().join("web"), &out, &mut files);
    // No server part there: the sign-in page would lead nowhere.
    for name in SIGN_IN {
        let _ = fs::remove_file(out.join(name));
    }
    files.retain(|f| f.is_file());
    stamp(&out, &files);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn the_servers_site_is_stamped_before_it_is_compressed() {
        let dir = std::env::temp_dir().join(format!("efpc-xtask-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (web, out) = (dir.join("web"), dir.join("out"));
        fs::create_dir_all(web.join("pkg")).unwrap();
        for (name, text) in [
            ("index.html", "<meta charset=\"utf-8\">"),
            ("sw.js", "const VERSION = 'dev';\nconst FILES = [];\n"),
            ("pkg/efpc.wasm", "engine"),
            ("signin.html", "in"),
            ("signin.js", "enter"),
        ] {
            fs::write(web.join(name), text).unwrap();
        }
        server_site(&web, &out);
        let read = |name: &str| fs::read_to_string(out.join(name)).unwrap();
        let unpacked = |name: &str| {
            let mut text = String::new();
            let file = fs::File::open(out.join(format!("{name}.gz"))).unwrap();
            flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
            text
        };
        let (index, sw) = (read("index.html"), read("sw.js"));
        let version = sw.split("const VERSION = '").nth(1).unwrap().split('\'').next().unwrap();
        assert_eq!(version.len(), 16);
        assert!(index.contains(&format!("content=\"{version}\"")), "{index}");
        assert!(sw.contains("const FILES = ['index.html', 'pkg/efpc.wasm'];"), "{sw}");
        for name in ["index.html", "sw.js", "pkg/efpc.wasm", "signin.html", "signin.js"] {
            assert_eq!(unpacked(name), read(name), "{name}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
