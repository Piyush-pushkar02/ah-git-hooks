//! Locating the real git and running internal queries against it.

use std::ffi::OsString;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

static SELF_EXE: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Canonical path of the running binary (computed once).
pub fn self_exe() -> Option<PathBuf> {
    SELF_EXE
        .get_or_init(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| std::fs::canonicalize(p).ok())
        })
        .clone()
}

fn is_exec_file(p: &Path) -> bool {
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Does `p` (following symlinks) refer to the running binary? Compares device and inode, so no
/// canonicalisation of every candidate is needed.
pub fn is_self(p: &Path) -> bool {
    let (Some(me), Ok(m)) = (self_exe(), std::fs::metadata(p)) else {
        return false;
    };
    match std::fs::metadata(me) {
        Ok(s) => s.dev() == m.dev() && s.ino() == m.ino(),
        Err(_) => false,
    }
}

const STUB_GIT: &str = "/usr/bin/git";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const DEFAULT_DEVELOPER_DIR: &str = "/Library/Developer/CommandLineTools";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const XCODE_SELECT_LINK: &str = "/var/db/xcode_select_link";

/// The developer dir `xcrun` would use, from injectable inputs: `$DEVELOPER_DIR` if non-empty, else
/// the target of the xcode-select link, else the Command Line Tools default.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn developer_dir(env: Option<OsString>, link_target: Option<PathBuf>) -> PathBuf {
    env.filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or(link_target)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_DEVELOPER_DIR))
}

/// macOS: `/usr/bin/git` is an `xcrun` stub that looks up and execs the toolchain git, which costs
/// a noticeable extra process start per call. Resolve the toolchain git without a subprocess.
#[cfg(target_os = "macos")]
fn toolchain_git(resolved: &Path) -> Option<PathBuf> {
    if std::fs::canonicalize(resolved).ok()? != Path::new(STUB_GIT) {
        return None;
    }
    let dev = developer_dir(
        std::env::var_os("DEVELOPER_DIR"),
        std::fs::read_link(XCODE_SELECT_LINK).ok(),
    );
    if !dev.is_absolute() {
        return None;
    }
    let cand = dev.join("usr/bin/git");
    (is_exec_file(&cand) && !is_self(&cand)).then_some(cand)
}

/// The real git, and (macOS) the `/usr/bin/git` stub it was resolved from, if any.
#[derive(Debug, Clone)]
pub struct Found {
    pub path: PathBuf,
    pub via_stub: Option<PathBuf>,
}

/// Real git: `AH_GIT_REAL_GIT` (used as given, unless it is ah-git itself), else the first `git`
/// on PATH that is not ah-git, else `/usr/bin/git`; on macOS a result that is the xcrun stub is
/// replaced by the toolchain git. Pure filesystem work; no subprocess.
pub fn find_detailed() -> Found {
    if let Some(p) = std::env::var_os("AH_GIT_REAL_GIT").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(p);
        if !is_self(&p) {
            return Found {
                path: p,
                via_stub: None,
            };
        }
    }
    let mut base = PathBuf::from(STUB_GIT);
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let cand = dir.join("git");
            if is_exec_file(&cand) && !is_self(&cand) {
                base = cand;
                break;
            }
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(t) = toolchain_git(&base) {
        return Found {
            path: t,
            via_stub: Some(base),
        };
    }
    Found {
        path: base,
        via_stub: None,
    }
}

pub fn find() -> PathBuf {
    find_detailed().path
}

/// Run `git <opts> <args>`; stdout (trimmed) on success.
pub fn query(real: &Path, opts: &[OsString], args: &[&str]) -> Option<String> {
    let out = Command::new(real)
        .args(opts)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&out.stdout)
            .trim_end_matches('\n')
            .to_string(),
    )
}

#[derive(Debug, Clone)]
pub struct RepoCtx {
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
    pub bare: bool,
    pub root: Option<PathBuf>,
    /// What `git rev-parse --git-path hooks` reports (honours `core.hooksPath`).
    pub hooks_path: PathBuf,
}

pub fn discover(real: &Path, opts: &[OsString]) -> Option<RepoCtx> {
    // One process; in a bare repo the final --show-toplevel dies after the earlier lines printed.
    // `--path-format=absolute` makes a relative core.hooksPath absolute against the cwd, so
    // callers only trust `hooks_path` when it equals the default `<common>/hooks`.
    let out = Command::new(real)
        .args(opts)
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--is-bare-repository",
            "--absolute-git-dir",
            "--git-common-dir",
            "--git-path",
            "hooks",
            "--show-toplevel",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() < 4 {
        return None;
    }
    Some(RepoCtx {
        bare: lines[0] == "true",
        git_dir: PathBuf::from(lines[1]),
        common_dir: PathBuf::from(lines[2]),
        hooks_path: PathBuf::from(lines[3]),
        root: lines.get(4).map(PathBuf::from),
    })
}

/// Result of the in-process, subprocess-free look for a repo `.ah-git/`.
#[derive(Debug, PartialEq, Eq)]
pub enum Walk {
    /// No `.ah-git/` at or below the repository boundary: repo hooks cannot apply.
    NoRepoHooks,
    /// `.ah-git/` found in this directory (the presumed work tree root).
    Found(PathBuf),
    /// Cannot decide cheaply (`GIT_DIR`, `--work-tree`, ...): use the `rev-parse` path.
    Unsure,
}

/// Directory git would start from: cwd moved by every `-C <path>` in order.
fn start_dir(opts: &[OsString]) -> Option<PathBuf> {
    let mut dir = std::env::current_dir().ok()?;
    let mut it = opts.iter();
    while let Some(a) = it.next() {
        if a == "-C" {
            let v = it.next()?;
            if v.is_empty() {
                continue;
            }
            let p = Path::new(v);
            dir = if p.is_absolute() {
                p.to_path_buf()
            } else {
                dir.join(p)
            };
        }
    }
    std::fs::canonicalize(dir).ok()
}

/// Walk up from the start directory looking for `.ah-git/`, stopping at the first directory that
/// has a `.git` entry (file or directory: plain repo, linked worktree, submodule).
pub fn locate(opts: &[OsString]) -> Walk {
    for v in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_CEILING_DIRECTORIES",
    ] {
        if std::env::var_os(v).is_some() {
            return Walk::Unsure;
        }
    }
    let lossy = |a: &OsString| a.to_string_lossy().into_owned();
    if opts.iter().map(lossy).any(|a| {
        a == "--git-dir"
            || a == "--work-tree"
            || a.starts_with("--git-dir=")
            || a.starts_with("--work-tree=")
    }) {
        return Walk::Unsure;
    }
    let Some(start) = start_dir(opts) else {
        return Walk::Unsure;
    };
    let mut dir = start.as_path();
    loop {
        if dir.join(".ah-git").is_dir() {
            return Walk::Found(dir.to_path_buf());
        }
        if std::fs::symlink_metadata(dir.join(".git")).is_ok() {
            return Walk::NoRepoHooks;
        }
        match dir.parent() {
            Some(p) => dir = p,
            None => return Walk::NoRepoHooks,
        }
    }
}

/// Repository context for a hook process without spawning git: hooks run with the work tree root
/// as cwd, so a `.git` directory there is the repo. Only used when no `GIT_DIR`-style variable
/// could say otherwise; a linked worktree or submodule (`.git` is a file) needs the `rev-parse` path.
pub fn quick_ctx() -> Option<RepoCtx> {
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"] {
        if std::env::var_os(v).is_some() {
            return None;
        }
    }
    let cwd = std::env::current_dir().ok()?;
    let gd = cwd.join(".git");
    if !gd.is_dir() || gd.join("commondir").is_file() {
        return None;
    }
    Some(RepoCtx {
        hooks_path: gd.join("hooks"),
        git_dir: gd.clone(),
        common_dir: gd,
        bare: false,
        root: Some(cwd),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn developer_dir_precedence() {
        let l = Some(PathBuf::from("/Applications/Xcode.app/Contents/Developer"));
        assert_eq!(
            developer_dir(Some("/opt/dev".into()), l.clone()),
            PathBuf::from("/opt/dev"),
            "env wins"
        );
        assert_eq!(
            developer_dir(Some("".into()), l.clone()),
            PathBuf::from("/Applications/Xcode.app/Contents/Developer"),
            "empty env is ignored"
        );
        assert_eq!(
            developer_dir(None, l),
            PathBuf::from("/Applications/Xcode.app/Contents/Developer")
        );
        assert_eq!(
            developer_dir(None, None),
            PathBuf::from(DEFAULT_DEVELOPER_DIR)
        );
    }
}
