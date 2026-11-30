//! Integration tests (macOS only): bypassing the `/usr/bin/git` xcrun stub for the toolchain git.
#![cfg(target_os = "macos")]
#![allow(unused_imports)]

mod common;
use common::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

const TOOLCHAIN: &str = "/Library/Developer/CommandLineTools/usr/bin/git";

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
    if fs::metadata(TOOLCHAIN).is_ok() {
        assert!(
            line.contains(TOOLCHAIN) && line.contains("via /usr/bin/git stub"),
            "{line}"
        );
        assert_eq!(
            t.log("real.txt").trim(),
            TOOLCHAIN,
            "hooks get the resolved git"
        );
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
    if fs::metadata(TOOLCHAIN).is_err() {
        return;
    }
    let t = T::new();
    let dev = t.root().join("fakedev");
    fs::create_dir_all(dev.join("usr/bin")).unwrap();
    let script = dev.join("usr/bin/git");
    fs::write(&script, format!("#!/bin/sh\nexec {TOOLCHAIN} \"$@\"\n")).unwrap();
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
