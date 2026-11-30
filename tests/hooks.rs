//! Integration tests: hook folders: ordering, native vs wrapper-level timing, chaining, recursion.
#![allow(unused_imports)]

mod common;
use common::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

#[test]
fn failing_commit_hook_blocks_and_passing_allows() {
    let t = T::new();
    t.hook("commit/10-fail", "echo nope >&2; exit 3");
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "x"]);
    assert!(!o.status.success(), "{}", s(&o));
    assert!(
        s(&o).contains("ah-git: commit blocked by hook '10-fail' (exit 3)"),
        "{}",
        s(&o)
    );
    assert!(s(&o).contains("nope"));
    assert_eq!(t.commit_count(), 1);
    fs::remove_file(t.repo.join(".ah-git/commit/10-fail")).unwrap();
    t.trust();
    t.hook("commit/10-ok", "exit 0");
    let o = t.gg(&["commit", "-a", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.commit_count(), 2);
}

#[test]
fn blocks_through_the_git_shim_too() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    t.write("a.txt", "2\n");
    let o = t.shim(&["commit", "-a", "-m", "x"]);
    assert!(!o.status.success(), "{}", s(&o));
    assert_eq!(t.commit_count(), 1);
}

#[test]
fn hook_sees_index_produced_by_commit_a() {
    let t = T::new();
    t.hook("commit/10-index", "git diff --cached --name-only | grep -qx a.txt || { echo 'a.txt not staged' >&2; exit 1; }");
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    // path-limited commit: only b.txt is committed, hook must see exactly that
    t.write("b.txt", "b\n");
    t.write("a.txt", "3\n");
    t.real(&["add", "b.txt"]);
    t.hook("commit/10-index", "[ \"$(git diff --cached --name-only)\" = b.txt ] || { git diff --cached --name-only >&2; exit 1; }");
    let o = t.gg(&["commit", "-m", "y", "b.txt"]);
    assert!(o.status.success(), "{}", s(&o));
}

#[test]
fn pre_push_gets_args_and_ref_lines_and_can_block() {
    let t = T::new();
    let remote = t.root().join("remote.git");
    t.real(&[
        "init",
        "-q",
        "--bare",
        "-b",
        "main",
        remote.to_str().unwrap(),
    ]);
    t.real(&["remote", "add", "origin", remote.to_str().unwrap()]);
    let out = t.p("stdin.txt");
    let args = t.p("args.txt");
    t.hook(
        "push/10-record",
        &format!("cat > {out}; echo \"$1 $2 [$AH_GIT_ARGS]\" > {args}"),
    );
    let o = t.gg(&["push", "origin", "main"]);
    assert!(o.status.success(), "{}", s(&o));
    let stdin = t.log("stdin.txt");
    let f: Vec<&str> = stdin.split_whitespace().collect();
    assert_eq!(f.len(), 4, "{stdin:?}");
    assert_eq!(f[0], "refs/heads/main");
    assert_eq!(f[1].len(), 40);
    assert_eq!(f[2], "refs/heads/main");
    assert_eq!(f[3], "0".repeat(40));
    let a = t.log("args.txt");
    assert!(a.starts_with("origin "), "{a}");
    assert!(a.contains("[origin main]"), "{a}");

    // a failing hook blocks the push; the remote ref stays where it was
    let before = String::from_utf8(
        t.real(&[
            "--git-dir",
            remote.to_str().unwrap(),
            "rev-parse",
            "refs/heads/main",
        ])
        .stdout,
    )
    .unwrap();
    t.hook("push/20-fail", "exit 1");
    t.write("a.txt", "2\n");
    t.real(&["commit", "-q", "-a", "-m", "more"]);
    let o = t.gg(&["push", "origin", "main"]);
    assert!(!o.status.success(), "{}", s(&o));
    assert!(
        s(&o).contains("push blocked by hook '20-fail' (exit 1)"),
        "{}",
        s(&o)
    );
    let after = String::from_utf8(
        t.real(&[
            "--git-dir",
            remote.to_str().unwrap(),
            "rev-parse",
            "refs/heads/main",
        ])
        .stdout,
    )
    .unwrap();
    assert_eq!(before, after);
}

#[test]
fn existing_git_hook_is_chained() {
    let t = T::new();
    t.hook(
        "commit/10-cfg",
        &format!("echo cfg >> {}", t.p("order.txt")),
    );
    let orig = t.hook_in(
        &t.repo.join(".git/hooks"),
        "pre-commit",
        &format!("echo orig >> {}", t.p("order.txt")),
    );
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("order.txt"), "cfg\norig\n");
    // a failing original hook blocks as well
    fs::write(&orig, "#!/bin/sh\nexit 4\n").unwrap();
    t.write("a.txt", "3\n");
    let o = t.gg(&["commit", "-a", "-m", "y"]);
    assert!(!o.status.success());
    assert!(s(&o).contains("original hook"), "{}", s(&o));
}

#[test]
fn arbitrary_subcommand_folder_blocks() {
    let t = T::new();
    t.hook(
        "tag/10-no",
        "echo \"sub=$AH_GIT_SUBCOMMAND args=$*\" >&2; exit 1",
    );
    let o = t.gg(&["tag", "v1"]);
    assert!(!o.status.success());
    assert!(
        s(&o).contains("tag blocked by hook '10-no' (exit 1)"),
        "{}",
        s(&o)
    );
    assert!(s(&o).contains("sub=tag args=v1"), "{}", s(&o));
    assert!(t.real(&["tag"]).stdout.is_empty());
}

#[test]
fn post_commit_native_and_post_cmd_wrapper_hooks() {
    let t = T::new();
    t.hook(
        "post-commit/10-n",
        &format!("echo native >> {}", t.p("post.txt")),
    );
    t.hook(
        "post-tag/10-w",
        &format!(
            "echo \"wrapper $AH_GIT_SUBCOMMAND $* $(git tag)\" >> {}",
            t.p("post.txt")
        ),
    );
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("post.txt"), "native\n");
    let o = t.gg(&["tag", "v1"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("post.txt"), "native\nwrapper tag v1 v1\n");
    // not run when git fails (tag exists), and a failing post hook fails the wrapper
    let o = t.gg(&["tag", "v1"]);
    assert!(!o.status.success());
    assert_eq!(t.log("post.txt"), "native\nwrapper tag v1 v1\n");
    t.hook("post-tag/20-bad", "exit 7");
    let o = t.gg(&["tag", "v2"]);
    assert_eq!(o.status.code(), Some(7), "{}", s(&o));
    assert!(
        s(&o).contains("post-tag failed in hook '20-bad' (exit 7)"),
        "{}",
        s(&o)
    );
    assert!(String::from_utf8_lossy(&t.real(&["tag"]).stdout).contains("v2"));
}

#[test]
fn recursion_guard() {
    let t = T::new();
    let c = t.p("count.txt");
    t.hook(
        "status/10-nested",
        &format!("n=$(cat {c} 2>/dev/null || echo 0); echo $((n+1)) > {c}; [ \"$n\" -lt 5 ] || exit 9; git status >/dev/null; [ -n \"$AH_GIT_DEPTH\" ]"),
    );
    let o = t.shim(&["status"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("count.txt").trim(), "1");
}

#[test]
fn lexical_order_and_stop_at_first_failure() {
    let t = T::new();
    let log = t.p("order.txt");
    t.hook("commit/20-b", &format!("echo b >> {log}"));
    t.hook("commit/10-a", &format!("echo a >> {log}"));
    t.hook("commit/100-c", &format!("echo c >> {log}"));
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("order.txt"), "a\nc\nb\n"); // lexical: 10-a < 100-c < 20-b
    fs::remove_file(t.root().join("order.txt")).unwrap();
    t.hook("commit/15-fail", &format!("echo f >> {log}; exit 1"));
    t.write("a.txt", "3\n");
    let o = t.gg(&["commit", "-a", "-m", "y"]);
    assert!(!o.status.success());
    assert!(s(&o).contains("blocked by hook '15-fail'"));
    assert_eq!(t.log("order.txt"), "a\nc\nf\n"); // stops after 15-fail, 20-b never runs
}

#[test]
fn skipped_files_and_non_executable_failure() {
    let t = T::new();
    let d = t.repo.join(".ah-git/commit");
    t.hook("commit/10-ok", "exit 0");
    for n in [
        "README.md",
        "notes.txt",
        "x.sample",
        "y.disabled",
        ".hidden",
    ] {
        fs::write(d.join(n), "#!/bin/sh\nexit 1\n").unwrap();
    }
    t.hook("commit/.dot", "exit 1");
    t.trust();
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));

    fs::write(d.join("30-forgot-chmod"), "#!/bin/sh\nexit 0\n").unwrap();
    t.trust();
    t.write("a.txt", "3\n");
    let o = t.gg(&["commit", "-a", "-m", "y"]);
    assert!(!o.status.success());
    assert!(
        s(&o).contains("30-forgot-chmod")
            && s(&o).contains("chmod +x")
            && s(&o).contains(".disabled"),
        "{}",
        s(&o)
    );
    assert_eq!(t.commit_count(), 2);
    // doctor reports it
    let mut c = Command::new(BIN);
    t.envs(&mut c);
    let o = c.arg("doctor").current_dir(&t.repo).output().unwrap();
    assert!(s(&o).contains("PROBLEM"), "{}", s(&o));
}

#[test]
fn commit_and_pre_commit_folders_both_run() {
    let t = T::new();
    let log = t.p("order.txt");
    t.hook("pre-commit/10-p", &format!("echo pre >> {log}"));
    t.hook("commit/10-c", &format!("echo commit >> {log}"));
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("order.txt"), "commit\npre\n");
}

#[test]
fn commit_msg_folder_receives_message_file() {
    let t = T::new();
    t.hook(
        "commit-msg/10-msg",
        &format!("cat \"$1\" > {}; grep -q TICKET \"$1\"", t.p("msg.txt")),
    );
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "no reference"]);
    assert!(!o.status.success(), "{}", s(&o));
    assert!(
        s(&o).contains("commit-msg blocked by hook '10-msg'"),
        "{}",
        s(&o)
    );
    let o = t.gg(&["commit", "-a", "-m", "TICKET-1 fix"]);
    assert!(o.status.success(), "{}", s(&o));
    assert!(t.log("msg.txt").contains("TICKET-1 fix"));
}

#[test]
fn global_root_runs_before_repo_hooks() {
    let t = T::new();
    let log = t.p("order.txt");
    t.hook_in(
        &t.root().join("xdg/ah-git"),
        "commit/50-global",
        &format!("echo global >> {log}"),
    );
    t.hook("commit/10-repo", &format!("echo repo >> {log}"));
    t.write("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("order.txt"), "global\nrepo\n");
    // a global root alone activates ah-git in a repo without .ah-git/
    let t2 = T::new();
    t2.hook_in(&t2.root().join("xdg/ah-git"), "commit/10-g", "exit 1");
    t2.write("a.txt", "2\n");
    let o = t2.gg(&["commit", "-a", "-m", "x"]);
    assert!(!o.status.success(), "{}", s(&o));
    let o = t2.gg(&["commit", "-a", "-n", "-m", "x"]);
    assert_eq!(o.status.code(), Some(1));
}
