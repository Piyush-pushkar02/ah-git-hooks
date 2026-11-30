//! Per-repo trust gate: a repo's `.ah-git/` tree is only executed once the user has approved
//! its current SHA-256 fingerprint.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Status {
    Trusted,
    /// Nothing was ever trusted for this repo.
    New,
    /// Something was trusted before, but the tree differs now.
    Changed,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Trusted => "trusted",
            Status::New => "new",
            Status::Changed => "changed",
        }
    }
}

fn collect(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let is_link = std::fs::symlink_metadata(&p)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        if !is_link && p.is_dir() {
            collect(&p, base, out);
        } else {
            out.push(p.strip_prefix(base).unwrap_or(&p).to_path_buf());
        }
    }
}

/// Hash of relative path, executable bit and content of every file (symlinks: target + content).
pub fn fingerprint(dir: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut files = Vec::new();
    collect(dir, dir, &mut files);
    files.sort();
    let mut h = Sha256::new();
    for rel in files {
        let full = dir.join(&rel);
        h.update(b"F\0");
        h.update(rel.as_os_str().as_bytes());
        h.update(b"\0");
        if let Ok(t) = std::fs::read_link(&full) {
            h.update(b"L\0");
            h.update(t.as_os_str().as_bytes());
            h.update(b"\0");
        }
        let exec = std::fs::metadata(&full)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
        h.update(if exec { b"x\0" } else { b"-\0" });
        match std::fs::read(&full) {
            Ok(c) => {
                h.update((c.len() as u64).to_le_bytes());
                h.update(&c);
            }
            Err(_) => h.update(b"unreadable\0"),
        }
    }
    format!("{:x}", h.finalize())
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    /// canonical common dir -> fingerprint -> unix timestamp trusted
    #[serde(default)]
    repos: BTreeMap<String, BTreeMap<String, u64>>,
}

/// `$XDG_STATE_HOME/ah-git` (else `~/.local/state/ah-git`).
pub fn state_dir() -> Option<PathBuf> {
    store_path().and_then(|p| p.parent().map(Path::to_path_buf))
}

pub fn store_path() -> Option<PathBuf> {
    if let Some(x) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(x).join("ah-git/trust.toml"));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state/ah-git/trust.toml"))
}

fn key(common: &Path) -> String {
    std::fs::canonicalize(common)
        .unwrap_or_else(|_| common.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// An unreadable or malformed store counts as empty, i.e. nothing is trusted (fail closed).
fn load() -> Store {
    store_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(s: &Store) -> Result<(), String> {
    use std::io::Write;
    let p = store_path().ok_or("cannot locate the trust store (set HOME or XDG_STATE_HOME)")?;
    let dir = p.parent().unwrap();
    let mut b = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.recursive(true);
    b.create(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let text = toml::to_string_pretty(s).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".trust.toml.tmp{}", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(&tmp, &p).map_err(|e| format!("{}: {e}", p.display()))
}

pub fn status(common: &Path, repo_dir: &Path) -> Status {
    let s = load();
    match s.repos.get(&key(common)) {
        None => Status::New,
        Some(set) if set.contains_key(&fingerprint(repo_dir)) => Status::Trusted,
        Some(set) if set.is_empty() => Status::New,
        Some(_) => Status::Changed,
    }
}

pub fn trust(common: &Path, repo_dir: &Path) -> Result<(), String> {
    let mut s = load();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    s.repos
        .entry(key(common))
        .or_default()
        .insert(fingerprint(repo_dir), now);
    save(&s)
}

pub fn untrust(common: &Path) -> Result<bool, String> {
    let mut s = load();
    let had = s.repos.remove(&key(common)).is_some();
    if had {
        save(&s)?;
    }
    Ok(had)
}

pub fn interactive() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

pub fn print_listing(repo_dir: &Path) {
    for (folder, files) in crate::config::describe_repo_dir(repo_dir) {
        eprintln!("  {folder}/");
        for f in files {
            eprintln!("    {f}");
        }
    }
    if repo_dir.join("config.toml").is_file() {
        eprintln!("  config.toml");
    }
}

fn confirm() -> bool {
    use std::io::Write;
    eprint!("Trust these hooks and continue? [y/N] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).is_ok()
        && matches!(line.trim(), "y" | "Y" | "yes" | "Yes")
}

/// The gate for a guarded command in an untrusted repo. Returns only when the user trusted it.
pub fn gate(root: &Path, repo_dir: &Path, common: &Path, st: Status) {
    let how = if st == Status::Changed {
        "changed since you trusted them"
    } else {
        "new"
    };
    if !interactive() {
        eprintln!(
            "ah-git: hooks in {} are not trusted ({}). Review them and run: ah-git trust",
            repo_dir.display(),
            if st == Status::Changed {
                "changed"
            } else {
                "new"
            }
        );
        std::process::exit(1);
    }
    eprintln!(
        "ah-git: {} has hooks that are not trusted ({how}):",
        root.display()
    );
    print_listing(repo_dir);
    if !confirm() {
        std::process::exit(1);
    }
    if let Err(e) = trust(common, repo_dir) {
        eprintln!("ah-git: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(p: &Path, c: &str, mode: u32) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, c).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn fingerprint_tracks_content_mode_names_and_additions() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        put(&r.join("commit/10-a"), "echo a", 0o755);
        let f0 = fingerprint(r);
        assert_eq!(f0, fingerprint(r), "stable");
        put(&r.join("commit/10-a"), "echo b", 0o755);
        let f1 = fingerprint(r);
        assert_ne!(f0, f1, "content");
        std::fs::set_permissions(
            r.join("commit/10-a"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let f2 = fingerprint(r);
        assert_ne!(f1, f2, "exec bit");
        std::fs::rename(r.join("commit/10-a"), r.join("commit/20-a")).unwrap();
        assert_ne!(f2, fingerprint(r), "rename");
        let f3 = fingerprint(r);
        put(&r.join("config.toml"), "", 0o644);
        assert_ne!(f3, fingerprint(r), "addition");
    }

    #[test]
    fn symlink_target_and_content_count() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path().join("g");
        put(&d.path().join("real1"), "1", 0o755);
        put(&d.path().join("real2"), "1", 0o755);
        std::fs::create_dir_all(r.join("commit")).unwrap();
        std::os::unix::fs::symlink(d.path().join("real1"), r.join("commit/10-l")).unwrap();
        let a = fingerprint(&r);
        put(&d.path().join("real1"), "changed", 0o755);
        let b = fingerprint(&r);
        assert_ne!(a, b, "resolved content");
        std::fs::remove_file(r.join("commit/10-l")).unwrap();
        std::os::unix::fs::symlink(d.path().join("real2"), r.join("commit/10-l")).unwrap();
        put(&d.path().join("real2"), "changed", 0o755);
        assert_ne!(b, fingerprint(&r), "link target");
    }
}
