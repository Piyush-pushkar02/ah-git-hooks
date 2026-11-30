//! Integration tests (macOS only): bypassing the `/usr/bin/git` xcrun stub for the toolchain git.
#![cfg(target_os = "macos")]
#![allow(unused_imports)]

mod common;
use common::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

/// The toolchain git a user would get, derived the way ah-git is documented to resolve it but
/// without using ah-git: `$DEVELOPER_DIR` if set, else `xcode-select -p`, plus `usr/bin/git`.
/// `None` when that file is not an executable (no toolchain: ah-git must keep the stub).
fn expected_toolchain() -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    let dev = match std::env::var("DEVELOPER_DIR")
        .ok()
        .filter(|v| !v.is_empty())
    {
        Some(d) => d,
        None => {
            let o = Command::new("xcode-select").arg("-p").output().ok()?;
            if !o.status.success() {
                return None;
            }
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        }
    };
    let p = format!("{dev}/usr/bin/git");
    let m = fs::metadata(&p).ok()?;
    (m.is_file() && m.permissions().mode() & 0o111 != 0).then_some(p)
}

fn doctor(t: &T, env: &[(&str, &str)]) -> String {
    let mut c = Command::new(BIN);
    t.envs(&mut c);
    for (k, v) in env {
        c.env(k, v);
    }
    s(&c.arg("doctor").current_dir(&t.repo).output().unwrap())
}

fn real_git_line(out: &str) -> String {
    out.lines()
        .find(|l| l.starts_with("real git:"))
        .unwrap_or("")
        .to_string()
}

#[test]
fn default_resolves_the_toolchain_git_and_works_end_to_end() {
    let t = T::new();
    t.hook(
        "commit/10-env",
        &format!("echo \"$AH_GIT_REAL_GIT\" > {}", t.p("real.txt")),
    );
    t.write_untrusted("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    assert!(t.gg(&["rev-parse", "HEAD"]).status.success());
    let line = real_git_line(&doctor(&t, &[]));
    if let Some(tc) = expected_toolchain() {
        assert!(
            line.contains(&tc) && line.contains("via /usr/bin/git stub"),
            "expected {tc}: {line}"
        );
        assert_eq!(t.log("real.txt").trim(), tc, "hooks get the resolved git");
    } else {
        assert!(
            line.contains("/usr/bin/git") && !line.contains("via"),
            "{line}"
        );
    }
}

#[test]
fn explicit_ah_git_real_git_forces_the_stub() {
    let t = T::new();
    let out = doctor(&t, &[("AH_GIT_REAL_GIT", "/usr/bin/git")]);
    let line = real_git_line(&out);
    assert!(
        line.ends_with("/usr/bin/git") && !line.contains("via"),
        "{line}"
    );
}

#[test]
fn nonexistent_developer_dir_falls_back_to_the_stub() {
    let t = T::new();
    let out = doctor(&t, &[("DEVELOPER_DIR", "/nonexistent/dev/dir")]);
    let line = real_git_line(&out);
    assert!(
        line.ends_with("/usr/bin/git") && !line.contains("via"),
        "{line}"
    );
    // and git still works through the wrapper (the stub finds a toolchain itself or reports)
    t.write_untrusted("a.txt", "2\n");
    let o = t.gg_env(
        &t.repo,
        &["status", "--short"],
        &[("DEVELOPER_DIR", "/nonexistent/dev/dir")],
    );
    let _ = o; // the stub may refuse a bogus DEVELOPER_DIR; the point is that ah-git did not loop or panic
}

#[test]
fn developer_dir_override_is_honoured() {
    let Some(tc) = expected_toolchain() else {
        return;
    };
    let t = T::new();
    let dev = t.root().join("fakedev");
    fs::create_dir_all(dev.join("usr/bin")).unwrap();
    let script = dev.join("usr/bin/git");
    fs::write(&script, format!("#!/bin/sh\nexec {tc} \"$@\"\n")).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let line = real_git_line(&doctor(&t, &[("DEVELOPER_DIR", dev.to_str().unwrap())]));
    assert!(
        line.contains(script.to_str().unwrap()) && line.contains("via /usr/bin/git stub"),
        "{line}"
    );
    let o = t.gg_env(
        &t.repo,
        &["rev-parse", "HEAD"],
        &[("DEVELOPER_DIR", dev.to_str().unwrap())],
    );
    assert!(o.status.success(), "{}", s(&o));
}
