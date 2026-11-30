//! `ah-git doctor`: report what would be enforced in the current directory.

use crate::config::{self, Cfg};
use crate::{hooks, realgit, trust};
use std::path::PathBuf;

fn path_shim_first() -> Option<PathBuf> {
    let me = realgit::self_exe()?;
    for d in std::env::split_paths(&std::env::var_os("PATH")?) {
        let c = d.join("git");
        if hooks::is_executable_file(&c) {
            return if std::fs::canonicalize(&c).ok().as_ref() == Some(&me) {
                Some(c)
            } else {
                None
            };
        }
    }
    None
}

fn describe_root(cfg: &Cfg) {
    let mut folders = config::folder_names(cfg);
    for f in config::NATIVE.iter().chain(["commit", "push"].iter()) {
        folders.remove(*f);
        folders.insert((*f).to_string());
    }
    folders.retain(|f| cfg.roots.iter().any(|r| r.path.join(f).is_dir()));
    if folders.is_empty() {
        println!("  (no hook folders)");
    }
    for f in folders {
        let when = match config::native_event_for_folder(&f) {
            Some(ev) if ev != f => format!("at native {ev}"),
            Some(_) => "at native event".to_string(),
            None if f.starts_with("post-") => "after the command succeeds".to_string(),
            None => "before the command".to_string(),
        };
        println!("  {f}/  ({when})");
        for r in &cfg.roots {
            let l = config::list_folder(&r.path.join(&f));
            let tag = if r.global { "global" } else { "repo" };
            for h in &l.hooks {
                println!("    run   [{tag}] {}", h.path.display());
            }
            for s in &l.skipped {
                println!("    skip  [{tag}] {}", s.display());
            }
            for p in &l.problems {
                println!("    PROBLEM [{tag}] {p}");
            }
        }
    }
}

pub fn doctor() -> i32 {
    let found = realgit::find_detailed();
    let real = found.path.clone();
    match &found.via_stub {
        Some(stub) => println!(
            "real git:      {} (via {} stub -> toolchain)",
            real.display(),
            stub.display()
        ),
        None => println!("real git:      {}", real.display()),
    }
    let ctx = realgit::discover(&real, &[]);
    let root = ctx.as_ref().and_then(|c| c.root.clone());
    match &root {
        Some(r) => println!("repo root:     {}", r.display()),
        None => println!("repo root:     (not in a work tree: ah-git is pure passthrough here)"),
    }
    println!(
        "global root:   {}",
        config::global_root()
            .map(|p| format!(
                "{} ({})",
                p.display(),
                if p.is_dir() { "present" } else { "absent" }
            ))
            .unwrap_or_else(|| "(unknown)".into())
    );
    let mut rc = 0;
    if let Some(ctx) = &ctx {
        if let Some(r) = &root {
            let rd = config::repo_root_dir(r);
            if rd.is_dir() {
                println!(
                    "trust:         {}",
                    match trust::status(&ctx.common_dir, &rd) {
                        trust::Status::Trusted => "trusted".to_string(),
                        st => format!(
                            "UNTRUSTED ({}): repo hooks will not run; run `ah-git trust`",
                            st.word()
                        ),
                    }
                );
            }
        }
    }
    println!(
        "trust store:   {}",
        trust::store_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(unknown)".into())
    );
    match config::load(root.as_deref(), true) {
        Err(e) => {
            println!("config:        INVALID: {e}  (commands fail closed)");
            rc = 1;
        }
        Ok(None) => println!("config:        none found (pure passthrough)"),
        Ok(Some(cfg)) => {
            println!(
                "config:        ok, allow_no_verify = {}",
                cfg.allow_no_verify
            );
            println!("hook folders:");
            describe_root(&cfg);
            if let Some(ctx) = &ctx {
                let orig = hooks::original_hooks_dir(&real, &[], ctx);
                println!("original hooks dir: {}", orig.display());
                let names = hooks::original_hook_names(&orig);
                if names.is_empty() {
                    println!("  chained original hooks: none");
                }
                for n in names {
                    println!("  chained original hook: {n}");
                }
                println!(
                    "dispatcher dir: {}",
                    hooks::dispatch_dir(&ctx.common_dir).display()
                );
            }
        }
    }
    match path_shim_first() {
        Some(p) => println!("git shim:      yes, {} is first in PATH", p.display()),
        None => {
            println!("git shim:      no (run `ah-git install-shim` and put its dir first in PATH)")
        }
    }
    rc
}
