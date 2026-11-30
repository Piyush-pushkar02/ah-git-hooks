//! `ah-git doctor`: report what would be enforced in the current directory.

use crate::config::{self, Cfg};
use crate::{global, hooks, realgit, trust};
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
                "config:        ok, allow_no_verify = {}, allow_skip = {}",
                cfg.allow_no_verify, cfg.allow_skip
            );
            println!("hook folders:");
            describe_root(&cfg);
            if let Some(ctx) = &ctx {
                let orig = hooks::original_hooks_dir(&real, &[], ctx);
                println!("original hooks dir: {}", orig.display());
                let names = hooks::chained_names(&orig);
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
    global_mode_report(&real, ctx.as_ref());
    match path_shim_first() {
        Some(p) => println!("git shim:      yes, {} is first in PATH", p.display()),
        None => {
            println!("git shim:      no (run `ah-git install-shim` and put its dir first in PATH)")
        }
    }
    rc
}

/// Machine-wide mode: on or off, the configured path, a repo-local override, the saved previous value.
fn global_mode_report(real: &std::path::Path, ctx: Option<&realgit::RepoCtx>) {
    let ours = global::hooks_dir();
    let value = realgit::query(
        real,
        &[],
        &[
            "config",
            "--global",
            "--type=path",
            "--get",
            "core.hooksPath",
        ],
    )
    .filter(|v| !v.is_empty());
    let on = match (&value, &ours) {
        (Some(v), Some(o)) => {
            std::path::Path::new(v) == o
                || std::fs::canonicalize(v)
                    .ok()
                    .is_some_and(|c| Some(c) == std::fs::canonicalize(o).ok())
        }
        _ => false,
    };
    match (&value, on) {
        (_, true) => {
            let stale = ours
                .as_ref()
                .map(|o| global::stale_dispatchers(o))
                .unwrap_or_default();
            println!(
                "global mode:   on ({}), {} hooks{}",
                value.as_deref().unwrap_or(""),
                if global::all_hooks() {
                    "all"
                } else {
                    "default set (no reference-transaction, post-index-change, fsmonitor-watchman, p4-*, sendemail-validate)"
                },
                if stale.is_empty() {
                    String::new()
                } else {
                    format!(
                        "\n  STALE dispatchers ({}): symlink target missing or not this binary; run `ah-git install-global`",
                        stale.join(", ")
                    )
                }
            );
        }
        (Some(v), false) => {
            println!("global mode:   off (global core.hooksPath is {v}, not ah-git's)")
        }
        (None, false) => println!("global mode:   off (run `ah-git install-global` to enable)"),
    }
    if let Some(p) = global::previous_dir() {
        println!(
            "  previous global core.hooksPath (saved, chained): {}",
            p.display()
        );
    }
    if let (Some(c), true, Some(o)) = (ctx, on, &ours) {
        // names this repo needs but the installed global dir does not cover
        let have = global::installed_names(o);
        let mut need: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut orig_dirs = vec![c.common_dir.join("hooks")];
        orig_dirs.extend(global::previous_dir());
        for d in &orig_dirs {
            need.extend(hooks::original_hook_names(d));
        }
        if let Ok(Some(cfg)) = config::load(c.root.as_deref(), true) {
            for f in config::folder_names(&cfg) {
                if let Some(ev) = config::native_event_for_folder(&f) {
                    if config::folder_nonempty_in(&cfg, &f) {
                        need.insert(ev.to_string());
                    }
                }
            }
        }
        let missing: Vec<&String> = need
            .iter()
            .filter(|n| config::CLIENT_HOOKS.contains(&n.as_str()) && !have.contains(n))
            .collect();
        if !missing.is_empty() {
            println!(
                "  WARNING: global mode does not cover {}: they never reach ah-git through plain git here; run `ah-git install-global --all-hooks`",
                missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            );
        }
    }
    if ctx.is_some() {
        if let Some(local) =
            realgit::query(real, &[], &["config", "--local", "--get", "core.hooksPath"])
                .filter(|v| !v.is_empty())
        {
            println!(
                "  this repo's core.hooksPath is {local}: {}",
                if on {
                    "it OVERRIDES global mode, plain git here never reaches ah-git"
                } else {
                    "plain git here uses it"
                }
            );
        } else if on {
            println!(
                "  this repo has no local core.hooksPath: global mode applies to plain git here"
            );
        }
    }
}
