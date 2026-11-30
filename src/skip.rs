//! The explicit, logged bypass: `git --ah-skip=<reason> <command>`.
//!
//! A skip is a one-shot token: the wrapper writes a random token file (mode 0600) to the state
//! dir, hands only its id to git (and so to the hook processes) in `AH_GIT_SKIP_TOKEN`, and deletes
//! the file when git has finished. `ah-git hook` honours a skip only if the file exists, has not
//! expired and names this repository, so setting the variable by hand does nothing. Every skip is
//! appended to `skip.log`, which is a local, user-editable audit aid, not a tamper-proof record.

use crate::trust;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub const TOKEN_ENV: &str = "AH_GIT_SKIP_TOKEN";
/// How long a token stays valid if the wrapper dies before removing it.
const TOKEN_TTL_SECS: u64 = 300;

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn token_dir() -> Option<PathBuf> {
    trust::state_dir().map(|d| d.join("skip-tokens"))
}

pub fn log_path() -> Option<PathBuf> {
    trust::state_dir().map(|d| d.join("skip.log"))
}

fn canon(p: &Path) -> String {
    std::fs::canonicalize(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true).mode(0o700);
    b.create(dir)
}

/// 128 random bits from the OS, hex encoded.
fn random_id() -> Result<String, String> {
    let mut buf = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .map_err(|e| format!("cannot read /dev/urandom: {e}"))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Delete expired token files.
fn gc(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let expired = std::fs::read_to_string(e.path())
            .ok()
            .and_then(|t| parse(&t).map(|(_, exp)| exp))
            .map(|exp| exp < now())
            .unwrap_or(true);
        if expired {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// `(common dir, expiry)` of a token file's content.
fn parse(text: &str) -> Option<(String, u64)> {
    let mut common = None;
    let mut exp = None;
    for l in text.lines() {
        if let Some(v) = l.strip_prefix("common=") {
            common = Some(v.to_string());
        } else if let Some(v) = l.strip_prefix("expires=") {
            exp = v.parse().ok();
        }
    }
    Some((common?, exp?))
}

/// Create a token bound to this repository; returns its id.
pub fn new_token(common: &Path) -> Result<String, String> {
    let dir = token_dir().ok_or("cannot locate the state dir (set HOME or XDG_STATE_HOME)")?;
    private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    gc(&dir);
    let id = random_id()?;
    let body = format!(
        "pid={}\ncommon={}\nexpires={}\n",
        std::process::id(),
        canon(common),
        now() + TOKEN_TTL_SECS
    );
    let path = dir.join(&id);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    Ok(id)
}

pub fn remove_token(id: &str) {
    if let (true, Some(dir)) = (valid_id(id), token_dir()) {
        let _ = std::fs::remove_file(dir.join(id));
    }
}

/// Is a skip for this repository in force (valid, unexpired token named by the environment)?
pub fn token_valid(common: &Path) -> bool {
    let Some(id) = std::env::var(TOKEN_ENV).ok().filter(|i| valid_id(i)) else {
        return false;
    };
    let Some(dir) = token_dir() else { return false };
    let Ok(text) = std::fs::read_to_string(dir.join(id)) else {
        return false;
    };
    match parse(&text) {
        Some((c, exp)) => exp >= now() && c == canon(common),
        None => false,
    }
}

/// `2026-11-30T10:45:41Z` for a unix time (UTC).
pub fn rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Append one line to `skip.log` and return its path. Tab separated:
/// time, repo root, command (shell quoted), reason, user.
pub fn log_skip(root: &Path, sub_and_args: &[String], reason: &str) -> Result<PathBuf, String> {
    let path = log_path().ok_or("cannot locate the state dir (set HOME or XDG_STATE_HOME)")?;
    if let Some(dir) = path.parent() {
        private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut cmd = vec!["git".to_string()];
    cmd.extend(sub_and_args.iter().cloned());
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "unknown".into());
    let line = format!(
        "{}\t{}\t{}\t{}\t{}\n",
        rfc3339(now()),
        clean(&root.to_string_lossy()),
        clean(&shell_words::join(&cmd)),
        clean(reason),
        clean(&user)
    );
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    Ok(path)
}

/// `ah-git skips [--repo] [-n N]`
pub fn skips_cmd(args: &[std::ffi::OsString]) -> i32 {
    let mut only_repo = false;
    let mut n = 20usize;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.to_string_lossy().as_ref() {
            "--repo" => only_repo = true,
            "-n" => match it.next().and_then(|v| v.to_string_lossy().parse().ok()) {
                Some(v) => n = v,
                None => {
                    eprintln!("ah-git: -n needs a number");
                    return 2;
                }
            },
            other => {
                eprintln!("ah-git: unknown argument {other}\nusage: ah-git skips [--repo] [-n N]");
                return 2;
            }
        }
    }
    let root = if only_repo {
        let real = crate::realgit::find();
        match crate::realgit::discover(&real, &[]).and_then(|c| c.root) {
            Some(r) => Some(r.to_string_lossy().into_owned()),
            None => {
                eprintln!("ah-git: --repo needs to be run inside a work tree");
                return 1;
            }
        }
    } else {
        None
    };
    let text = log_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| {
            root.as_deref()
                .is_none_or(|r| l.split('\t').nth(1) == Some(r))
        })
        .collect();
    if lines.is_empty() {
        println!("no skips recorded");
        return 0;
    }
    println!("time\trepo\tcommand\treason\tuser");
    for l in &lines[lines.len().saturating_sub(n)..] {
        println!("{l}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_known_values() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(1_796_016_290), "2026-11-30T05:24:50Z");
    }

    #[test]
    fn ids_are_validated() {
        assert!(valid_id(&"a1".repeat(16)));
        assert!(!valid_id("../../etc/passwd"));
        assert!(!valid_id(&"g".repeat(32)));
    }
}
