//! Wrapper mode: behave like git, with enforcement layered on.

use crate::args::{self, lossy};
use crate::config::{self, Cfg};
use crate::hooks::{self, RunCtx};
use crate::realgit;
use crate::trust;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Read-only commands that still run (with a warning) when the configuration is broken.
const SAFE_WHEN_BROKEN: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "config",
    "help",
    "rev-parse",
    "ls-files",
    "ls-tree",
    "cat-file",
    "blame",
    "describe",
    "grep",
    "version",
];

fn exec_git(real: &Path, args: &[OsString], env: &[(&str, OsString)]) -> ! {
    let mut c = Command::new(real);
    c.args(args);
    for (k, v) in env {
        c.env(k, v);
    }
    let err = c.exec();
    eprintln!("ah-git: cannot exec {}: {err}", real.display());
    std::process::exit(127)
}

pub fn run(args: Vec<OsString>) -> ! {
    let real = realgit::find();
    let parsed = args::parse_global(&args);
    let Some(sub_idx) = parsed.sub_idx else {
        exec_git(&real, &args, &[])
    };
    let sub_raw = lossy(&args[sub_idx]);
    if matches!(sub_raw.as_str(), "clone" | "init" | "help" | "version") {
        exec_git(&real, &args, &[]);
    }
    let global = config::global_root().filter(|g| g.is_dir());

    // Fast paths: decided from the file system alone, before any real-git subprocess.
    let walk = realgit::locate(&parsed.query_opts);
    let mut roots: Vec<PathBuf> = global.iter().cloned().collect();
    match &walk {
        realgit::Walk::NoRepoHooks if global.is_none() => exec_git(&real, &args, &[]),
        realgit::Walk::Found(r) => roots.push(config::repo_root_dir(r)),
        _ => {}
    }
    if walk != realgit::Walk::Unsure && config::read_only_clear(&sub_raw, &roots) {
        exec_git(&real, &args, &[]);
    }

    // Slow path: one combined rev-parse.
    let ctx = match realgit::discover(&real, &parsed.query_opts) {
        Some(c) if !c.bare && c.root.is_some() => c,
        _ => exec_git(&real, &args, &[]),
    };
    let root = ctx.root.clone().unwrap();
    let repo_dir = config::repo_root_dir(&root);
    let repo_present = repo_dir.is_dir();
    if !repo_present && global.is_none() {
        exec_git(&real, &args, &[]);
    }
    if walk == realgit::Walk::Unsure {
        let mut r: Vec<PathBuf> = global.iter().cloned().collect();
        if repo_present {
            r.push(repo_dir.clone());
        }
        if config::read_only_clear(&sub_raw, &r) {
            exec_git(&real, &args, &[]);
        }
    }

    // Aliases are only looked up (a subprocess) for names that are not known builtins.
    let user_rest: Vec<OsString> = args[sub_idx + 1..].to_vec();
    let rest_str: Vec<String> = user_rest.iter().map(|s| lossy(s)).collect();
    let mut lookup = |name: &str| {
        realgit::query(
            &real,
            &parsed.query_opts,
            &["config", "--get", &format!("alias.{name}")],
        )
    };
    let resolved = args::resolve_alias(&sub_raw, &rest_str, &mut lookup);
    let eff = resolved.sub.clone();

    // The repo's .ah-git/ only matters (and is only hashed) if something in it applies here.
    let relevant = repo_present && config::repo_relevant(&repo_dir, &eff);
    let tstatus = if relevant {
        trust::status(&ctx.common_dir, &repo_dir)
    } else {
        trust::Status::Trusted
    };
    let include_repo = relevant && tstatus == trust::Status::Trusted;
    let mut cfg = load_cfg(&root, include_repo, &real, &args, &sub_raw);
    if cfg.is_none() && !(relevant && tstatus != trust::Status::Trusted) {
        exec_git(&real, &args, &[]);
    }

    // 0. trust gate: an untrusted .ah-git/ is never executed
    if tstatus != trust::Status::Trusted {
        if guarded(&repo_dir, &eff) {
            trust::gate(&root, &repo_dir, &ctx.common_dir, tstatus);
            cfg = load_cfg(&root, true, &real, &args, &sub_raw);
        } else if cfg.is_none() {
            exec_git(&real, &args, &[]);
        }
    }
    let cfg = cfg.expect("config present");

    // 1. hook-skipping flags
    if !cfg.allow_no_verify && !resolved.shell_alias {
        if let Some(flag) = args::skip_flag(&eff, &resolved.args) {
            eprintln!(
                "ah-git: refusing '{flag}' for 'git {eff}': skipping hooks is disabled here.\n\
                 ah-git: set `allow_no_verify = true` under [settings] in {} to permit it.",
                cfg.settings_path.display()
            );
            std::process::exit(1);
        }
    }

    // 2. problems in hook folders (non-executable files) fail closed
    if let Err(e) = check_folders(&cfg, &eff) {
        eprintln!("ah-git: {e}");
        std::process::exit(1);
    }

    let depth_set = std::env::var_os("AH_GIT_DEPTH").is_some();
    let rc = RunCtx {
        root: &root,
        real: &real,
        extra_env: vec![("AH_GIT_DEPTH".into(), "1".into())],
        subcommand: Some(&eff),
    };

    // 3. wrapper-level pre hooks (commit/push run at their native points instead)
    let wrapper_level = !depth_set && config::native_event_for_folder(&eff).is_none();
    if wrapper_level {
        match hooks::run_folder(&cfg, &eff, &user_rest, None, &rc) {
            Ok(Some((name, code))) => {
                eprintln!("ah-git: {eff} blocked by hook '{name}' (exit {code})");
                std::process::exit(code.max(1));
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("ah-git: {e}");
                std::process::exit(1);
            }
        }
    }
    let post_folder = format!("post-{eff}");
    let has_post = wrapper_level
        && !config::is_native(&post_folder)
        && config::folder_hooks(&cfg, &post_folder)
            .map(|h| !h.is_empty())
            .unwrap_or(false);

    // 4. dispatcher + hooksPath injection
    let Some(exe) = realgit::self_exe() else {
        eprintln!("ah-git: cannot determine own path");
        std::process::exit(1)
    };
    let orig = hooks::original_hooks_dir(&real, &parsed.query_opts, &ctx);
    let mut names: BTreeSet<String> = match hooks::native_events_with_hooks(&cfg) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("ah-git: {e}");
            std::process::exit(1)
        }
    };
    names.extend(hooks::original_hook_names(&orig));
    let dir = hooks::dispatch_dir(&ctx.common_dir);
    if let Err(e) = hooks::ensure_dispatchers(&dir, &names, &exe) {
        eprintln!(
            "ah-git: cannot write dispatcher hooks in {}: {e}",
            dir.display()
        );
        std::process::exit(1);
    }
    let mut new_args: Vec<OsString> = args[..sub_idx].to_vec();
    new_args.push("-c".into());
    new_args.push(format!("core.hooksPath={}", dir.display()).into());
    new_args.extend(args[sub_idx..].iter().cloned());
    let env: Vec<(&str, OsString)> = vec![
        ("AH_GIT_ORIG_HOOKS", orig.into_os_string()),
        ("AH_GIT_REAL_GIT", real.clone().into_os_string()),
        ("AH_GIT_ARGS", shell_words::join(&rest_str).into()),
    ];

    if !has_post {
        exec_git(&real, &new_args, &env);
    }
    let mut c = Command::new(&real);
    c.args(&new_args);
    for (k, v) in &env {
        c.env(k, v);
    }
    let code = match c.status() {
        Ok(s) => hooks::status_code(s),
        Err(e) => {
            eprintln!("ah-git: cannot run {}: {e}", real.display());
            127
        }
    };
    if code != 0 {
        std::process::exit(code);
    }
    match hooks::run_folder(&cfg, &post_folder, &user_rest, None, &rc) {
        Ok(Some((name, code))) => {
            eprintln!("ah-git: {post_folder} failed in hook '{name}' (exit {code})");
            std::process::exit(code.max(1));
        }
        Ok(None) => std::process::exit(0),
        Err(e) => {
            eprintln!("ah-git: {e}");
            std::process::exit(1);
        }
    }
}

/// Non-executable files in folders that matter for this invocation fail closed.
fn check_folders(cfg: &Cfg, eff: &str) -> Result<(), String> {
    let post = format!("post-{eff}");
    for f in config::folder_names(cfg) {
        let relevant = config::native_event_for_folder(&f).is_some() || f == eff || f == post;
        if relevant {
            config::folder_hooks(cfg, &f)?;
        }
    }
    Ok(())
}

fn load_cfg(
    root: &Path,
    include_repo: bool,
    real: &Path,
    args: &[OsString],
    sub_raw: &str,
) -> Option<Cfg> {
    match config::load(Some(root), include_repo) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ah-git: {e}");
            if SAFE_WHEN_BROKEN.contains(&sub_raw) {
                eprintln!(
                    "ah-git: warning: configuration is broken, running '{sub_raw}' unguarded"
                );
                exec_git(real, args, &[]);
            }
            eprintln!("ah-git: refusing to run 'git {sub_raw}' with a broken configuration");
            std::process::exit(1)
        }
    }
}

/// Subcommands that native-event folders (commit/, push/, pre-commit/, ...) can affect.
const NATIVE_GATED: &[&str] = &[
    "commit",
    "push",
    "merge",
    "pull",
    "rebase",
    "am",
    "cherry-pick",
    "revert",
    "checkout",
    "switch",
    "gc",
];

/// Would the (untrusted) repo hooks apply to this subcommand?
fn guarded(repo_dir: &Path, eff: &str) -> bool {
    if config::folder_nonempty(&repo_dir.join(eff))
        || config::folder_nonempty(&repo_dir.join(format!("post-{eff}")))
    {
        return true;
    }
    if !NATIVE_GATED.contains(&eff) {
        return false;
    }
    config::folder_names_in(repo_dir).iter().any(|f| {
        config::native_event_for_folder(f).is_some() && config::folder_nonempty(&repo_dir.join(f))
    })
}
