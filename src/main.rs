//! ah-git: a transparent wrapper around git that enforces repo-declared hooks.
//!
//! Invoked as `git` (via a symlink shim) it is a drop-in for git; invoked as `ah-git` it offers
//! its own subcommands (`init`, `doctor`, `trust`, ...). See `docs/how-it-works.md`.

mod args;
mod cli;
mod config;
mod hooks;
mod realgit;
mod trust;
mod wrapper;

use std::ffi::OsString;
use std::path::Path;

fn main() {
    let argv: Vec<OsString> = std::env::args_os().collect();
    let base = argv
        .first()
        .and_then(|a| Path::new(a).file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if base == "git" {
        wrapper::run(argv[1..].to_vec());
    }
    let first = argv.get(1).map(|s| s.to_string_lossy().into_owned());
    let rest = || argv[2..].to_vec();
    let code = match first.as_deref() {
        Some("hook") => match argv.get(2) {
            Some(name) => hooks::hook_main(&name.to_string_lossy(), &argv[3..]),
            None => {
                eprint!("{}", cli::USAGE);
                2
            }
        },
        Some("git") | Some("--") => wrapper::run(rest()),
        Some("init") => cli::init(),
        Some("trust") => cli::trust_cmd(&rest()),
        Some("untrust") => cli::untrust_cmd(),
        Some("doctor") => cli::doctor(),
        Some("install-shim") => cli::install_shim(&rest()),
        Some("uninstall-shim") => cli::uninstall_shim(&rest()),
        Some("-h") | Some("--help") | Some("help") | None => {
            print!("{}", cli::USAGE);
            0
        }
        Some(other) => {
            eprintln!("ah-git: unknown command '{other}'\n{}", cli::USAGE);
            2
        }
    };
    std::process::exit(code);
}
