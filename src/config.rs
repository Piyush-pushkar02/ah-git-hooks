//! Hook-root discovery (`.ah-git/<cmd>/` folders) and the optional `[settings]` file.

use serde::Deserialize;
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The standard githooks names.
pub const NATIVE: &[&str] = &[
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "post-index-change",
];

pub fn is_native(name: &str) -> bool {
    NATIVE.contains(&name)
}

/// Folder name -> the native events at which it runs. `commit/` and `push/` map onto
/// pre-commit / pre-push; native-named folders run at their own event.
pub fn native_event_for_folder(folder: &str) -> Option<&'static str> {
    match folder {
        "commit" => Some("pre-commit"),
        "push" => Some("pre-push"),
        f => NATIVE.iter().copied().find(|n| *n == f),
    }
}

/// Folders executed at a native event, in order.
pub fn folders_for_event(event: &str) -> Vec<&str> {
    match event {
        "pre-commit" => vec!["commit", "pre-commit"],
        "pre-push" => vec!["push", "pre-push"],
        e => vec![e],
    }
}

#[derive(Debug, Clone)]
pub struct Root {
    pub path: PathBuf,
    pub global: bool,
}

#[derive(Debug)]
pub struct Cfg {
    /// Global root (if it exists) first, then the repo root (if it exists).
    pub roots: Vec<Root>,
    pub allow_no_verify: bool,
    /// `--ah-skip` is allowed unless a settings file says `allow_skip = false`.
    pub allow_skip: bool,
    /// The settings file that disabled `--ah-skip`, if any (for the refusal message).
    pub skip_disabled_by: Option<PathBuf>,
    /// File named in refusal messages.
    pub settings_path: PathBuf,
}

/// Parsed `[settings]` of one file.
#[derive(Default, Clone, Copy)]
struct Settings {
    allow_no_verify: Option<bool>,
    allow_skip: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    settings: RawSettings,
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawSettings {
    allow_no_verify: Option<bool>,
    allow_skip: Option<bool>,
}

pub fn global_root() -> Option<PathBuf> {
    if let Some(x) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(x).join("ah-git"));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/ah-git"))
}

pub fn repo_root_dir(root: &Path) -> PathBuf {
    root.join(".ah-git")
}

fn read_settings(dir: &Path) -> Result<Settings, String> {
    let p = dir.join("config.toml");
    if !p.is_file() {
        return Ok(Settings::default());
    }
    let text =
        std::fs::read_to_string(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
    let raw: RawFile =
        toml::from_str(&text).map_err(|e| format!("invalid config {}: {e}", p.display()))?;
    Ok(Settings {
        allow_no_verify: raw.settings.allow_no_verify,
        allow_skip: raw.settings.allow_skip,
    })
}

/// `Ok(None)` means "no ah-git here": pure passthrough.
/// `include_repo` is false when the repo's `.ah-git/` is not trusted: it is then not even read.
pub fn load(worktree: Option<&Path>, include_repo: bool) -> Result<Option<Cfg>, String> {
    let mut roots = Vec::new();
    let mut allow_global = Settings::default();
    let mut allow_repo = Settings::default();
    let mut settings_path = None;
    if let Some(g) = global_root().filter(|g| g.is_dir()) {
        allow_global = read_settings(&g)?;
        settings_path = Some(g.join("config.toml"));
        roots.push(Root {
            path: g,
            global: true,
        });
    }
    if let Some(w) = worktree.filter(|_| include_repo) {
        let r = repo_root_dir(w);
        if r.is_dir() {
            allow_repo = read_settings(&r)?;
            settings_path = Some(r.join("config.toml"));
            roots.push(Root {
                path: r,
                global: false,
            });
        }
    }
    let Some(settings_path) = settings_path else {
        return Ok(None);
    };
    // The user-level setting wins over the repo-level one, so a repo cannot loosen it.
    let allow_no_verify = allow_global
        .allow_no_verify
        .or(allow_repo.allow_no_verify)
        .unwrap_or(false);
    // `allow_skip` is on unless either file turns it off: a repo cannot re-enable what the
    // user's global config disabled, and a repo can still opt itself out.
    let skip_disabled_by = if allow_global.allow_skip == Some(false) {
        global_root().map(|g| g.join("config.toml"))
    } else if allow_repo.allow_skip == Some(false) {
        worktree.map(|w| repo_root_dir(w).join("config.toml"))
    } else {
        None
    };
    Ok(Some(Cfg {
        roots,
        allow_no_verify,
        allow_skip: skip_disabled_by.is_none(),
        skip_disabled_by,
        settings_path,
    }))
}

#[derive(Debug, Clone)]
pub struct HookFile {
    pub path: PathBuf,
    pub name: String,
}

#[derive(Debug, Default)]
pub struct Listing {
    pub hooks: Vec<HookFile>,
    pub skipped: Vec<PathBuf>,
    pub problems: Vec<String>,
}

pub fn is_skipped_name(n: &str) -> bool {
    n.starts_with('.')
        || [".md", ".txt", ".sample", ".disabled"]
            .iter()
            .any(|s| n.ends_with(s))
}

pub fn list_folder(dir: &Path) -> Listing {
    let mut l = Listing::default();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return l;
    };
    let mut names: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
    names.sort();
    for n in names {
        let name = n.to_string_lossy().into_owned();
        let path = dir.join(&n);
        if is_skipped_name(&name) {
            l.skipped.push(path);
            continue;
        }
        match std::fs::metadata(&path) {
            Ok(m) if m.is_file() => {
                if m.permissions().mode() & 0o111 != 0 {
                    l.hooks.push(HookFile { path, name });
                } else {
                    l.problems.push(format!(
                        "{} is not executable: run `chmod +x` on it, or rename it `{name}.disabled`",
                        path.display()
                    ));
                }
            }
            Ok(_) => l.skipped.push(path), // subdirectories are ignored
            Err(e) => l.problems.push(format!("{}: {e}", path.display())),
        }
    }
    l
}

/// All hooks of one folder across roots (global first). Problems fail closed.
pub fn folder_hooks(cfg: &Cfg, folder: &str) -> Result<Vec<HookFile>, String> {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for r in &cfg.roots {
        let l = list_folder(&r.path.join(folder));
        out.extend(l.hooks);
        problems.extend(l.problems);
    }
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(problems.join("\n"))
    }
}

/// Names of all sub-directories of the roots.
pub fn folder_names(cfg: &Cfg) -> BTreeSet<String> {
    let mut s = BTreeSet::new();
    for r in &cfg.roots {
        if let Ok(rd) = std::fs::read_dir(&r.path) {
            for e in rd.flatten() {
                if e.path().is_dir() {
                    let n = e.file_name().to_string_lossy().into_owned();
                    if !n.starts_with('.') {
                        s.insert(n);
                    }
                }
            }
        }
    }
    s
}

/// Does this folder contain anything that would run (or fail closed)?
pub fn folder_nonempty(dir: &Path) -> bool {
    let l = list_folder(dir);
    !l.hooks.is_empty() || !l.problems.is_empty()
}

/// Every folder of a repo `.ah-git/` with its non-skipped entries (for trust prompts).
pub fn describe_repo_dir(dir: &Path) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut names: Vec<_> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for n in names {
        if n.starts_with('.') {
            continue;
        }
        let l = list_folder(&dir.join(&n));
        let mut files: Vec<String> = l.hooks.iter().map(|h| h.name.clone()).collect();
        files.extend(l.problems.iter().map(|p| p.to_string()));
        if !files.is_empty() {
            out.push((n, files));
        }
    }
    out
}

pub fn folder_names_in(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    rd.flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect()
}

/// Builtins that only read. Git runs none of the hook events we dispatch for them (githooks(5)),
/// except the index-refresh events listed in [`READ_ONLY_NATIVE`], which we check separately.
pub const READ_ONLY: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "rev-parse",
    "rev-list",
    "ls-files",
    "ls-tree",
    "cat-file",
    "blame",
    "describe",
    "grep",
    "shortlog",
    "merge-base",
    "for-each-ref",
    "show-ref",
    "name-rev",
    "diff-index",
    "diff-tree",
    "diff-files",
    "check-ignore",
    "check-attr",
    "var",
    "version",
    "help",
    "config",
    "ls-remote",
];

/// Native folders that even read-only commands might trigger (index refresh, fsmonitor, ref
/// transactions).
const READ_ONLY_NATIVE: &[&str] = &[
    "post-index-change",
    "fsmonitor-watchman",
    "reference-transaction",
];

/// True when `sub` is a read-only builtin and none of the given hook roots has a folder that could
/// apply to it: the wrapper can then exec git untouched without hashing, trusting or injecting.
pub fn read_only_clear(sub: &str, roots: &[PathBuf]) -> bool {
    READ_ONLY.contains(&sub)
        && roots.iter().all(|r| {
            !r.join(sub).exists()
                && !r.join(format!("post-{sub}")).exists()
                && READ_ONLY_NATIVE.iter().all(|n| !r.join(n).exists())
        })
}

/// Could anything in this repo `.ah-git/` apply to `sub`? (A settings file counts: a broken one
/// must fail closed.)
pub fn repo_relevant(repo_dir: &Path, sub: &str) -> bool {
    repo_dir.join("config.toml").is_file()
        || folder_nonempty(&repo_dir.join(sub))
        || folder_nonempty(&repo_dir.join(format!("post-{sub}")))
        || folder_names_in(repo_dir)
            .iter()
            .any(|f| native_event_for_folder(f).is_some() && folder_nonempty(&repo_dir.join(f)))
}

/// Client-side hook names (githooks(5)) that the machine-wide dispatcher directory covers.
pub const CLIENT_HOOKS: &[&str] = &[
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "post-index-change",
    "reference-transaction",
];

/// Events whose failure aborts the git operation: an untrusted repo blocks them. The others only
/// get a warning.
pub const BLOCKING_EVENTS: &[&str] = &[
    "pre-commit",
    "commit-msg",
    "pre-push",
    "pre-merge-commit",
    "pre-rebase",
    "pre-applypatch",
    "applypatch-msg",
    "prepare-commit-msg",
];

/// Does `folder` hold anything in any root of `cfg`?
pub fn folder_nonempty_in(cfg: &Cfg, folder: &str) -> bool {
    cfg.roots
        .iter()
        .any(|r| folder_nonempty(&r.path.join(folder)))
}
