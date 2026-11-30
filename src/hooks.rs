//! Running hook files, the generated native-hook dispatcher, and `ah-git hook <name>`.

use crate::config::{self, Cfg, HookFile};
use crate::realgit;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{IsTerminal, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

pub fn status_code(s: ExitStatus) -> i32 {
    s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0))
}

/// Execute one program with optional buffered stdin. Returns its exit code (127 if it can't start).
pub fn run_program(
    prog: &Path,
    args: &[OsString],
    stdin: Option<&[u8]>,
    cwd: Option<&Path>,
    env: &[(String, String)],
) -> i32 {
    let mut cmd = Command::new(prog);
    cmd.args(args).envs(env.iter().map(|(k, v)| (k, v)));
    if let Some(c) = cwd {
        cmd.current_dir(c);
    }
    match stdin {
        Some(d) if !d.is_empty() => cmd.stdin(Stdio::piped()),
        Some(_) => cmd.stdin(Stdio::null()),
        None => cmd.stdin(Stdio::inherit()),
    };
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ah-git: cannot run {}: {e}", prog.display());
            return 127;
        }
    };
    let writer = match (stdin, child.stdin.take()) {
        (Some(d), Some(mut pipe)) if !d.is_empty() => {
            let data = d.to_vec();
            Some(std::thread::spawn(move || {
                let _ = pipe.write_all(&data);
            }))
        }
        _ => None,
    };
    let code = child.wait().map(status_code).unwrap_or(127);
    if let Some(w) = writer {
        let _ = w.join();
    }
    code
}

pub struct RunCtx<'a> {
    pub root: &'a Path,
    /// Real git, exported to hooks as `AH_GIT_REAL_GIT` and put first on their PATH as `git`.
    pub real: &'a Path,
    pub extra_env: Vec<(String, String)>,
    /// Value of AH_GIT_SUBCOMMAND; defaults to the folder name.
    pub subcommand: Option<&'a str>,
}

/// Run every hook of `folders` (global first within each). `Ok(Some((file, code)))` = blocked.
pub fn run_folder(
    cfg: &Cfg,
    folder: &str,
    args: &[OsString],
    stdin: Option<&[u8]>,
    rc: &RunCtx,
) -> Result<Option<(String, i32)>, String> {
    for h in config::folder_hooks(cfg, folder)? {
        let mut env = rc.extra_env.clone();
        env.extend(hook_env(rc.real));
        env.push((
            "AH_GIT_SUBCOMMAND".into(),
            rc.subcommand.unwrap_or(folder).into(),
        ));
        env.push((
            "AH_GIT_REPO_ROOT".into(),
            rc.root.to_string_lossy().into_owned(),
        ));
        let hd = h
            .path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        env.push(("AH_GIT_HOOK_DIR".into(), hd));
        let code = run_program(&h.path, args, stdin, Some(rc.root), &env);
        if code != 0 {
            return Ok(Some((hook_label(&h), code)));
        }
    }
    Ok(None)
}

fn hook_label(h: &HookFile) -> String {
    h.name.clone()
}

/// Environment for every hook: `git` inside a hook is the real git (no wrapper cost, no recursion).
/// A private `real-bin/git` symlink in the state dir is put first on PATH.
pub fn hook_env(real: &Path) -> Vec<(String, String)> {
    let real = if real.is_absolute() {
        real.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|c| c.join(real))
            .unwrap_or_else(|_| real.to_path_buf())
    };
    let mut env = vec![(
        "AH_GIT_REAL_GIT".to_string(),
        real.to_string_lossy().into_owned(),
    )];
    if let Some(dir) = real_bin_dir(&real) {
        let old = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![dir];
        paths.extend(std::env::split_paths(&old));
        if let Ok(p) = std::env::join_paths(paths) {
            env.push(("PATH".to_string(), p.to_string_lossy().into_owned()));
        }
    }
    env
}

fn real_bin_dir(real: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = crate::trust::state_dir()?.join("real-bin");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .ok()?;
    let link = dir.join("git");
    if std::fs::read_link(&link).ok().as_deref() != Some(real) {
        let tmp = dir.join(format!(".git.tmp{}", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        std::os::unix::fs::symlink(real, &tmp).ok()?;
        std::fs::rename(&tmp, &link).ok()?;
    }
    Some(dir)
}

pub fn dispatch_dir(common: &Path) -> PathBuf {
    common.join("ah-git").join("hooks")
}

/// Make `dir/<name>` a symlink to `exe` for every name (replacing old script dispatchers and
/// symlinks to other files). A dispatcher is the ah-git binary itself: it sees its own argv[0].
pub fn ensure_dispatchers(dir: &Path, names: &BTreeSet<String>, exe: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for n in names {
        let link = dir.join(n);
        if std::fs::read_link(&link).ok().as_deref() == Some(exe) {
            continue;
        }
        let tmp = dir.join(format!(".{n}.tmp{}", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        std::os::unix::fs::symlink(exe, &tmp)?;
        std::fs::rename(&tmp, &link)?;
    }
    Ok(())
}

/// Hooks directory git would have used without us.
pub fn original_hooks_dir(real: &Path, opts: &[OsString], ctx: &realgit::RepoCtx) -> PathBuf {
    let ours = dispatch_dir(&ctx.common_dir);
    let base = ctx.root.clone().unwrap_or_else(|| ctx.git_dir.clone());
    let global = crate::global::hooks_dir();
    let same = |p: &Path| {
        std::fs::canonicalize(p).ok() == std::fs::canonicalize(&ours).ok()
            || p == ours
            || global.as_ref().is_some_and(|g| {
                g == p || std::fs::canonicalize(p).ok() == std::fs::canonicalize(g).ok()
            })
    };
    let fallback = || match std::env::var_os("AH_GIT_ORIG_HOOKS").map(PathBuf::from) {
        Some(p) if !same(&p) => p,
        _ => ctx.common_dir.join("hooks"),
    };
    // The combined rev-parse already told us whether core.hooksPath is customised. Our own
    // machine-wide directory counts as "not customised" (never an original to chain).
    if ctx.hooks_path == ctx.common_dir.join("hooks")
        || crate::global::hooks_dir().is_some_and(|g| g == ctx.hooks_path)
    {
        return ctx.common_dir.join("hooks");
    }
    match realgit::query(
        real,
        opts,
        &["config", "--type=path", "--get", "core.hooksPath"],
    ) {
        Some(p) if !p.is_empty() => {
            let p = PathBuf::from(p);
            let p = if p.is_absolute() { p } else { base.join(p) };
            if same(&p) {
                fallback()
            } else {
                p
            }
        }
        _ => ctx.common_dir.join("hooks"),
    }
}

/// Hook names that have an original to chain: the original hooks dir plus the previous global one.
pub fn chained_names(orig: &Path) -> BTreeSet<String> {
    let mut names = original_hook_names(orig);
    if let Some(prev) = crate::global::previous_dir() {
        names.extend(original_hook_names(&prev));
    }
    names
}

pub fn is_executable_file(p: &Path) -> bool {
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Executable, non-sample, standard-named hooks of the original directory.
pub fn original_hook_names(orig: &Path) -> BTreeSet<String> {
    let mut s = BTreeSet::new();
    if let Ok(rd) = std::fs::read_dir(orig) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if config::is_native(&n) && is_executable_file(&e.path()) {
                s.insert(n);
            }
        }
    }
    s
}

/// Native events that need a dispatcher because some folder has hooks for them.
pub fn native_events_with_hooks(cfg: &Cfg) -> Result<BTreeSet<String>, String> {
    let mut s = BTreeSet::new();
    for f in config::folder_names(cfg) {
        if let Some(ev) = config::native_event_for_folder(&f) {
            if !config::folder_hooks(cfg, &f)?.is_empty() {
                s.insert(ev.to_string());
            }
        }
    }
    Ok(s)
}

fn read_stdin() -> Vec<u8> {
    let mut buf = Vec::new();
    if !std::io::stdin().is_terminal() {
        let _ = std::io::stdin().read_to_end(&mut buf);
    }
    buf
}

/// Entry for a dispatcher symlink (argv[0] is the hook name) and for `ah-git hook <event>`: decide
/// natively whether anything could apply, and only then do the real work.
pub fn hook_entry(event: &str, args: &[OsString]) -> i32 {
    if nothing_to_do(event) {
        return 0;
    }
    hook_main(event, args)
}

/// Cheap, subprocess-free "nothing can apply" check, before any git call, config parsing or
/// hashing: no `.ah-git/` folder for this event in the work tree or the global root, and no
/// original hook to chain. When it cannot be sure (linked worktree, no usable git dir) it says no.
fn nothing_to_do(event: &str) -> bool {
    let Ok(cwd) = std::env::current_dir() else {
        return false;
    };
    let gd = match std::env::var_os("GIT_DIR").filter(|v| !v.is_empty()) {
        Some(g) => cwd.join(g),
        None => cwd.join(".git"),
    };
    if !gd.is_dir() || gd.join("commondir").is_file() {
        return false;
    }
    let Some(groot) = config::global_root() else {
        return false;
    };
    for f in config::folders_for_event(event) {
        if cwd.join(".ah-git").join(f).exists() || groot.join(f).exists() {
            return false;
        }
    }
    let mut dirs = vec![gd.join("hooks")];
    dirs.extend(
        std::env::var_os("AH_GIT_ORIG_HOOKS")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
    );
    dirs.extend(crate::global::previous_dir());
    !dirs.iter().any(|d| {
        let p = d.join(event);
        is_executable_file(&p) && !crate::global::is_ours(&p)
    })
}

/// `ah-git hook <event> [args…]`, called by the generated dispatcher scripts (the per-repo ones
/// the wrapper injects and the machine-wide ones from `install-global`).
pub fn hook_main(event: &str, args: &[OsString]) -> i32 {
    let real = realgit::find();
    let ctx = realgit::quick_ctx().or_else(|| realgit::discover(&real, &[]));
    let root = ctx.as_ref().and_then(|c| c.root.clone());
    // An explicit `--ah-skip`: only a live token bound to this repo counts; the bare variable never does.
    let skipping = ctx
        .as_ref()
        .is_some_and(|c| crate::skip::token_valid(&c.common_dir));
    // Re-check trust: the tree may have changed since the wrapper approved it (or, in machine-wide
    // mode, nobody approved it yet). Untrusted repo hooks never run: blocking events are refused,
    // the others get one warning line.
    let mut include_repo = true;
    if let (Some(c), false) = (&ctx, skipping) {
        let rd = root.as_ref().map(|r| config::repo_root_dir(r));
        if let Some(rd) = rd.filter(|d| d.is_dir()) {
            let st = crate::trust::status(&c.common_dir, &rd);
            if st != crate::trust::Status::Trusted {
                include_repo = false;
                if config::folders_for_event(event)
                    .iter()
                    .any(|f| config::folder_nonempty(&rd.join(f)))
                {
                    if config::BLOCKING_EVENTS.contains(&event) {
                        eprintln!(
                            "ah-git: hooks in {} are not trusted ({}). Review them and run: ah-git trust",
                            rd.display(),
                            st.word()
                        );
                        return 1;
                    }
                    eprintln!(
                        "ah-git: warning: hooks in {} are not trusted ({}); not running them for {event}. Run: ah-git trust",
                        rd.display(),
                        st.word()
                    );
                }
            }
        }
    }
    let cfg = if skipping {
        None
    } else {
        match config::load(root.as_deref(), include_repo) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("ah-git: {e}\nah-git: refusing to continue with a broken configuration");
                return 1;
            }
        }
    };
    let stdin = read_stdin();
    let cwd = root
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    if let Some(cfg) = &cfg {
        let rc = RunCtx {
            root: &cwd,
            real: &real,
            extra_env: vec![],
            subcommand: None,
        };
        for folder in config::folders_for_event(event) {
            match run_folder(cfg, folder, args, Some(&stdin), &rc) {
                Err(e) => {
                    eprintln!("ah-git: {e}");
                    return 1;
                }
                Ok(Some((name, code))) => {
                    eprintln!("ah-git: {folder} blocked by hook '{name}' (exit {code})");
                    return code.max(1);
                }
                Ok(None) => {}
            }
        }
    }
    // Chain the hooks that were there before us: the repo's own (or the one the wrapper saw) and
    // the previous machine-wide directory. Never one of our own dispatchers.
    if let Some(ctx) = &ctx {
        let ours = dispatch_dir(&ctx.common_dir);
        let global = crate::global::hooks_dir();
        let own = |p: &Path| {
            let c = std::fs::canonicalize(p).ok();
            p == ours
                || global.as_deref() == Some(p)
                || (c.is_some()
                    && (c == std::fs::canonicalize(&ours).ok()
                        || c == global
                            .as_deref()
                            .and_then(|g| std::fs::canonicalize(g).ok())))
        };
        let primary = match (
            cfg.is_some() || skipping,
            std::env::var_os("AH_GIT_ORIG_HOOKS"),
        ) {
            (true, Some(p)) if !p.is_empty() => PathBuf::from(p),
            _ => ctx.common_dir.join("hooks"),
        };
        let mut dirs: Vec<PathBuf> = Vec::new();
        for d in std::iter::once(primary).chain(crate::global::previous_dir()) {
            if !own(&d) && !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        for dir in dirs {
            let path = dir.join(event);
            if is_executable_file(&path) && !crate::global::is_ours(&path) {
                let code = run_program(&path, args, Some(&stdin), None, &hook_env(&real));
                if code != 0 {
                    eprintln!(
                        "ah-git: {event} blocked by original hook '{}' (exit {code})",
                        path.display()
                    );
                    return code.max(1);
                }
            }
        }
    }
    0
}
