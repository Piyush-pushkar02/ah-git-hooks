//! Integration tests: refusal of hook-skipping flags and hooksPath overrides.
#![allow(unused_imports)]

mod common;
use common::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

#[test]
fn skip_flags_are_refused() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    t.hook("push/10-fail", "exit 1");
    for args in [
        vec!["commit", "--no-verify", "-m", "x"],
        vec!["commit", "-n", "-m", "x"],
        vec!["commit", "-anm", "x"],
        vec!["commit", "--no-verif", "-m", "x"],
        vec!["push", "--no-verify"],
        vec!["merge", "--no-verify", "HEAD"],
    ] {
        let o = t.gg(&args);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {}", s(&o));
        assert!(
            s(&o).contains("refusing") && s(&o).contains("allow_no_verify"),
            "{args:?}: {}",
            s(&o)
        );
        assert!(s(&o).contains("config.toml"));
    }
    assert_eq!(t.commit_count(), 1);
}

#[test]
fn false_positives_are_not_refused() {
    let t = T::new();
    t.hook("commit/10-ok", "exit 0");
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "n"]);
    assert!(o.status.success(), "{}", s(&o));
    let remote = t.root().join("remote.git");
    t.real(&["init", "-q", "--bare", remote.to_str().unwrap()]);
    t.real(&["remote", "add", "origin", remote.to_str().unwrap()]);
    let o = t.gg(&["push", "-n", "origin", "main"]);
    assert!(o.status.success(), "{}", s(&o));
    assert!(!s(&o).contains("refusing"));
}

#[test]
fn allow_no_verify_lets_flags_through() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    t.write(
        ".ah-git/config.toml",
        "[settings]\nallow_no_verify = true\n",
    );
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "--no-verify", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    t.write("a.txt", "3\n");
    let o = t.gg(&["commit", "-anm", "y"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.commit_count(), 3);
}

#[test]
fn hooks_path_override_does_not_help() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    t.write("a.txt", "2\n");
    let o = t.gg(&["-c", "core.hooksPath=/dev/null", "commit", "-a", "-m", "x"]);
    assert!(!o.status.success(), "{}", s(&o));
    assert!(s(&o).contains("blocked by hook"));
    assert_eq!(t.commit_count(), 1);
}

#[test]
fn alias_with_no_verify_is_refused() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    t.real(&["config", "alias.ci", "commit --no-verify"]);
    t.real(&["config", "alias.cim", "ci -m 'a b'"]);
    t.write("a.txt", "2\n");
    for args in [vec!["ci", "-a", "-m", "x"], vec!["cim", "-a"]] {
        let o = t.gg(&args);
        assert_eq!(o.status.code(), Some(1), "{}", s(&o));
        assert!(s(&o).contains("--no-verify"), "{}", s(&o));
    }
    assert_eq!(t.commit_count(), 1);
}
