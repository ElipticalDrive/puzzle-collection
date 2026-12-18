#!/usr/bin/env python3
"""check: the gate. Prints only problems and totals; full output in target/logs/.

  check.py [fmt] [clippy] [test [FILTER...]] [wasm] [page]   the named checks, in that order
  check.py all                                          every check

  fmt      cargo fmt --all --check
  clippy   cargo clippy on the whole workspace, warnings are errors; on stable (as CI) if installed
  test     cargo test on the whole workspace; with FILTERs (words after `test` that are not
           check names), only efpc-core tests whose name contains one of them, each of which
           must match a test, and the wasm crate's ABI test
  wasm     the engine builds for wasm32-unknown-unknown (release)
  page     the page and every puzzle of it run without an error in a headless Chromium
           (page_test.py, with drags, the wheel and leaving), and a built site moves to a new
           version (update_test.py: `pages` on a static host, `dist` on efpc-server), after cdp.py's self-test of its time limits and of how it ends a browser and time_wasm.py's (one board timed in the page's worker); skipped without
           a Chromium or the `websockets` module, unless CI is set: then it fails

Exit 0 when everything named passed. Run it alone, never through a pipe: a pipe's exit code
is the last command's, so `check.py ... | tail && git commit` commits on a failure."""
import importlib.util
import os
import pathlib
import subprocess
import sys
import time

import shot

REPO = pathlib.Path(__file__).resolve().parents[1]
LOGS = REPO / "target/logs"
CHECKS = ("fmt", "clippy", "test", "wasm", "page")


def run(name, *cmd, match=None):
    """Runs `cmd`; with `match`, a test name filter of it, running no test is a failure."""
    LOGS.mkdir(parents=True, exist_ok=True)
    start = time.time()
    r = subprocess.run(cmd, cwd=REPO, capture_output=True, text=True)
    out = r.stdout + r.stderr
    (LOGS / f"{name}.log").write_text(out)
    secs = time.time() - start
    if r.returncode:
        lines = [l for l in out.splitlines() if l.strip()]
        print(f"{name}: FAILED ({secs:.0f} s), log target/logs/{name}.log")
        print("    " + "\n    ".join(lines[-40:]))
        return False
    total = ""
    if name.startswith("test"):
        passed = sum(int(l.split("ok. ")[1].split(" passed")[0]) for l in out.splitlines() if "test result: ok." in l)
        total = f", {passed} tests"
        if match and not passed:
            print(f"{name}: FAILED, no test matches '{match}'")
            return False
    print(f"{name}: ok ({secs:.0f} s{total})")
    return True


def stable():
    """`+stable` for cargo when rustup lists that toolchain, else nothing."""
    try:
        r = subprocess.run(["rustup", "toolchain", "list"], cwd=REPO, capture_output=True, text=True)
    except FileNotFoundError:
        return []
    return ["+stable"] if any(l.startswith("stable") for l in r.stdout.splitlines()) else []


def page():
    try:
        shot.browser()
        missing = None if importlib.util.find_spec("websockets") else "the `websockets` module is not installed"
    except SystemExit:
        missing = "no Chromium found"
    if missing:
        failed = bool(os.environ.get("CI"))
        print(f"page: {'FAILED' if failed else 'skipped'}, {missing}")
        return not failed
    return (run("page-cdp", sys.executable, "scripts/cdp.py", "--self-test")
            and run("page-web", "cargo", "xtask", "web")
            and run("page-wasm-time", sys.executable, "scripts/time_wasm.py", "--self-test")
            and run("page", sys.executable, "scripts/page_test.py")
            and run("page-pages", "cargo", "xtask", "pages")
            and run("page-update", sys.executable, "scripts/update_test.py")
            and run("page-dist", "cargo", "xtask", "dist")
            and run("page-update-server", sys.executable, "scripts/update_test.py", "--server"))


def main():
    args = sys.argv[1:]
    if not args or args[0] in ("-h", "--help"):
        print(__doc__)
        return 0 if args else 2
    if args == ["all"]:
        args = list(CHECKS)
    wanted, filters = [], []
    for a in args:
        if a in CHECKS:
            wanted.append(a)
        elif "test" in wanted:
            filters.append(a)
        else:
            print(f"check.py: unknown check '{a}' (checks: {' '.join(CHECKS)}, all)")
            return 2
    ok = True
    for name in CHECKS:
        if name not in wanted:
            continue
        if name == "fmt":
            ok &= run("fmt", "cargo", "fmt", "--all", "--check")
        elif name == "clippy":
            ok &= run("clippy", "cargo", *stable(), "clippy", "-q", "--workspace", "--all-targets", "--", "-D", "warnings")
        elif name == "test" and filters:
            for f in filters:
                ok &= run(f"test-{f}", "cargo", "test", "-q", "-p", "efpc-core", f, match=f)
            abi = "a_game_through_the_abi"
            ok &= run("test-abi", "cargo", "test", "-q", "-p", "efpc-wasm", abi, match=abi)
        elif name == "test":
            ok &= run("test", "cargo", "test", "-q", "--workspace")
        elif name == "wasm":
            ok &= run("wasm", "cargo", "build", "-q", "-p", "efpc-wasm", "--lib", "--target",
                      "wasm32-unknown-unknown", "--release")
        elif name == "page":
            ok &= page()
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
