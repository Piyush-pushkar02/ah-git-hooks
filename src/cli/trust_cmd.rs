//! `ah-git trust` / `untrust`: approve or revoke a repo's `.ah-git/` hooks.

use crate::config;
use crate::realgit;
use crate::trust;
use std::ffi::OsString;

pub fn trust_cmd(args: &[OsString]) -> i32 {
    let yes = args.iter().any(|a| a == "--yes");
    if let Some(bad) = args.iter().find(|a| *a != "--yes") {
        eprintln!("ah-git: unknown argument {}", bad.to_string_lossy());
        return 2;
    }
    let real = realgit::find();
    let Some(ctx) = realgit::discover(&real, &[]) else {
        eprintln!("ah-git: not inside a git repository");
        return 1;
    };
    let Some(root) = ctx.root.clone() else {
        eprintln!("ah-git: not inside a work tree");
        return 1;
    };
    let rd = config::repo_root_dir(&root);
    if !rd.is_dir() {
        eprintln!("ah-git: {} does not exist", rd.display());
        return 1;
    }
    eprintln!("hooks in {}:", rd.display());
    trust::print_listing(&rd);
    if !yes {
        if !trust::interactive() {
            eprintln!("ah-git: not interactive; re-run with --yes to trust these hooks");
            return 1;
        }
        use std::io::{BufRead, Write};
        eprint!("Trust these hooks? [y/N] ");
        let _ = std::io::stderr().flush();
        let mut l = String::new();
        let _ = std::io::stdin().lock().read_line(&mut l);
        if !matches!(l.trim(), "y" | "Y" | "yes") {
            eprintln!("ah-git: not trusted");
            return 1;
        }
    }
    match trust::trust(&ctx.common_dir, &rd) {
        Ok(()) => {
            println!("trusted {}", rd.display());
            0
        }
        Err(e) => {
            eprintln!("ah-git: {e}");
            1
        }
    }
}

pub fn untrust_cmd() -> i32 {
    let real = realgit::find();
    let Some(ctx) = realgit::discover(&real, &[]) else {
        eprintln!("ah-git: not inside a git repository");
        return 1;
    };
    match trust::untrust(&ctx.common_dir) {
        Ok(true) => {
            println!("removed trust for this repository");
            0
        }
        Ok(false) => {
            println!("this repository was not trusted");
            0
        }
        Err(e) => {
            eprintln!("ah-git: {e}");
            1
        }
    }
}
