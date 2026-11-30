//! Integration tests: passthrough, fail-closed config, worktrees, subdirectories, init/shim.
#![allow(unused_imports)]

mod common;
use common::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

#[test]
fn malformed_config_fails_closed() {
    for bad in [
        "[settings\nallow_no_verify = true",
        "[settings]\nbogus = 1\n",
        "[[hook]]\nname='x'\n",
        "[settings]\nallow_no_verify = \"yes\"\n",
    ] {
        let t = T::new();
        t.write(".ah-git/config.toml", bad);
        t.write("a.txt", "2\n");
        let o = t.gg(&["commit", "-a", "-m", "x"]);
        assert!(!o.status.success(), "{bad}: {}", s(&o));
        assert!(s(&o).contains("config.toml"), "{}", s(&o));
        assert_eq!(t.commit_count(), 1);
        let o = t.gg(&["status"]);
        // read-only commands are exec'd untouched (no config is read), so no warning any more
        assert!(o.status.success(), "{}", s(&o));
    }
}

#[test]
fn no_config_is_passthrough() {
    let t = T::new();
    t.write("a.txt", "2\n");
    let o = t.shim(&["commit", "-a", "-n", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    assert!(!t.repo.join(".git/ah-git").exists());
    // outside any repo
    let out = t.root().join("elsewhere");
    fs::create_dir_all(&out).unwrap();
    let o = t.gg_in(&out, &["--version"]);
    assert!(
        o.status.success() && s(&o).contains("git version"),
        "{}",
        s(&o)
    );
    let o = t.gg_in(&out, &["init", "-q", "sub"]);
    assert!(o.status.success(), "{}", s(&o));
    assert!(out.join("sub/.git").exists());
    let o = t.gg_in(&out, &["status"]);
    assert!(!o.status.success()); // git's own "not a git repository"
}

#[test]
fn works_from_subdirectory_with_root_cwd() {
    let t = T::new();
    t.hook(
        "commit/10-pwd",
        &format!("pwd > {}; exit 1", t.p("pwd.txt")),
    );
    fs::create_dir_all(t.repo.join("sub/deep")).unwrap();
    t.write("a.txt", "2\n");
    let o = t.gg_in(&t.repo.join("sub/deep"), &["commit", "-a", "-m", "x"]);
    assert!(!o.status.success(), "{}", s(&o));
    assert_eq!(fs::canonicalize(t.log("pwd.txt").trim()).unwrap(), t.repo);
    // wrapper-level folder from a subdirectory as well
    t.hook(
        "tag/10-pwd",
        &format!(
            "pwd > {}; echo $AH_GIT_REPO_ROOT >> {}; exit 1",
            t.p("pwd2.txt"),
            t.p("pwd2.txt")
        ),
    );
    let o = t.gg_in(&t.repo.join("sub"), &["tag", "v"]);
    assert!(!o.status.success());
    assert!(t
        .log("pwd2.txt")
        .lines()
        .all(|l| fs::canonicalize(l).unwrap() == t.repo));
}

#[test]
fn works_in_linked_worktree() {
    let t = T::new();
    t.hook("commit/10-fail", "echo in-worktree-hook >&2; exit 1");
    t.real(&["add", "-f", ".ah-git"]);
    t.real(&["commit", "-q", "-m", "add hooks"]);
    let wt = t.root().join("wt");
    let o = t.gg(&[
        "worktree",
        "add",
        "-q",
        wt.to_str().unwrap(),
        "-b",
        "feature",
    ]);
    assert!(o.status.success(), "{}", s(&o));
    let o = t.gg_in(&wt, &["commit", "--allow-empty", "-m", "x"]);
    assert!(!o.status.success(), "{}", s(&o));
    assert!(s(&o).contains("in-worktree-hook"), "{}", s(&o));
    let o = t.gg_in(&wt, &["commit", "--allow-empty", "--no-verify", "-m", "x"]);
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn init_and_shim_commands() {
    let t = T::new();
    let mut c = Command::new(BIN);
    t.envs(&mut c);
    let o = c.arg("init").current_dir(&t.repo).output().unwrap();
    assert!(o.status.success(), "{}", s(&o));
    assert!(t.repo.join(".ah-git/commit/00-example.sample").exists());
    assert!(t.repo.join(".ah-git/push/00-example.sample").exists());
    assert!(t.repo.join(".ah-git/README.md").exists());
    let mut c = Command::new(BIN);
    t.envs(&mut c);
    assert!(!c
        .arg("init")
        .current_dir(&t.repo)
        .output()
        .unwrap()
        .status
        .success());
    // samples are inert
    t.write("a.txt", "2\n");
    assert!(t.gg(&["commit", "-a", "-m", "x"]).status.success());

    let dir = t.root().join("bin");
    let run = |a: &[&str]| {
        let mut c = Command::new(BIN);
        t.envs(&mut c);
        c.args(a).output().unwrap()
    };
    let o = run(&["install-shim", "--dir", dir.to_str().unwrap()]);
    assert!(
        o.status.success() && s(&o).contains("export PATH="),
        "{}",
        s(&o)
    );
    assert!(fs::symlink_metadata(dir.join("git"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(run(&["uninstall-shim", "--dir", dir.to_str().unwrap()])
        .status
        .success());
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("git"), "x").unwrap();
    assert!(!run(&["install-shim", "--dir", dir.to_str().unwrap()])
        .status
        .success());
    assert!(!run(&["uninstall-shim", "--dir", dir.to_str().unwrap()])
        .status
        .success());
}
