//! Integration tests: the subprocess-free fast paths, `-C`/`GIT_DIR` handling, repo boundaries,
//! and the real git that hooks see.
#![allow(unused_imports)]

mod common;
use common::*;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::process::Command;

#[test]
fn passthrough_repo_spawns_nothing_before_exec() {
    let t = T::new(); // no .ah-git
    let (o, calls) = t.counting(&t.repo, &["rev-parse", "HEAD"], &[]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(calls, vec!["rev-parse HEAD"], "only the exec itself");
    fs::create_dir_all(t.repo.join("sub/deep")).unwrap();
    let sub = t.repo.join("sub/deep");
    let (o, calls) = t.counting(&sub, &["status", "--short"], &[]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(calls.len(), 1, "{calls:?}");
    // -C from outside, and a mutating command: still a single invocation
    let (o, calls) = t.counting(
        &t.root(),
        &[
            "-C",
            t.repo.to_str().unwrap(),
            "commit",
            "--allow-empty",
            "-m",
            "x",
        ],
        &[],
    );
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(calls.len(), 1, "{calls:?}");
}

#[test]
fn read_only_builtin_in_ah_git_repo_is_one_invocation_even_untrusted() {
    let t = T::new();
    t.hook_raw("commit/10-x", &format!("echo ran >> {}", t.p("marker.txt"))); // untrusted
    for args in [
        vec!["status", "--short"],
        vec!["log", "--oneline"],
        vec!["rev-parse", "HEAD"],
        vec!["diff"],
    ] {
        let (o, calls) = t.counting(&t.repo, &args, &[]);
        assert!(o.status.success(), "{args:?}: {}", s(&o));
        assert_eq!(calls.len(), 1, "{args:?}: {calls:?}");
    }
    assert!(!t.root().join("marker.txt").exists());
    assert!(
        !t.repo.join(".git/ah-git").exists(),
        "no dispatcher generated"
    );
    // while the mutating command is still gated
    let (o, _) = t.counting(&t.repo, &["commit", "--allow-empty", "-m", "x"], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", s(&o));
    assert!(s(&o).contains("not trusted (new)"));
}

#[test]
fn status_folder_forces_the_full_path() {
    let t = T::new();
    t.hook_raw(
        "status/10-mark",
        &format!("echo status-hook >> {}", t.p("marker.txt")),
    );
    // untrusted: `status` is now guarded
    let o = t.gg(&["status"]);
    assert_eq!(o.status.code(), Some(1), "{}", s(&o));
    assert!(s(&o).contains("not trusted"), "{}", s(&o));
    assert!(!t.root().join("marker.txt").exists());
    t.trust();
    let (o, calls) = t.counting(&t.repo, &["status", "--short"], &[]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("marker.txt"), "status-hook\n");
    assert!(calls.len() > 1, "{calls:?}");
}

#[test]
fn dash_c_from_outside_is_still_guarded() {
    let t = T::new();
    t.hook_raw("commit/10-fail", "exit 1");
    t.write_untrusted("a.txt", "2\n");
    let outside = t.root();
    let repo = t.repo.to_str().unwrap().to_string();
    let o = t.gg_in(&outside, &["-C", &repo, "commit", "-a", "-m", "x"]);
    assert_eq!(o.status.code(), Some(1), "{}", s(&o));
    assert!(s(&o).contains("not trusted (new)"), "{}", s(&o));
    t.trust();
    let o = t.gg_in(
        &outside,
        &["-C", &repo, "commit", "-a", "--no-verify", "-m", "x"],
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(s(&o).contains("refusing '--no-verify'"), "{}", s(&o));
    let o = t.gg_in(&outside, &["-C", "repo", "commit", "-a", "-m", "x"]);
    assert!(s(&o).contains("blocked by hook '10-fail'"), "{}", s(&o));
    // -C into a subdirectory, and chained -C
    fs::create_dir_all(t.repo.join("sub")).unwrap();
    let o = t.gg_in(
        &outside,
        &["-C", &repo, "-C", "sub", "commit", "-a", "-m", "x"],
    );
    assert!(s(&o).contains("blocked by hook '10-fail'"), "{}", s(&o));
    assert_eq!(t.commit_count(), 1);
}

#[test]
fn git_dir_and_work_tree_fall_back_to_the_slow_path_and_still_enforce() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    t.write_untrusted("a.txt", "2\n");
    let gd = t.repo.join(".git").display().to_string();
    let wt = t.repo.display().to_string();
    let outside = t.root();
    // flags
    let o = t.gg_in(
        &outside,
        &[
            "--git-dir",
            &gd,
            "--work-tree",
            &wt,
            "commit",
            "-a",
            "-m",
            "x",
        ],
    );
    assert!(s(&o).contains("blocked by hook '10-fail'"), "{}", s(&o));
    let o = t.gg_in(
        &outside,
        &[
            "--git-dir",
            &gd,
            "--work-tree",
            &wt,
            "commit",
            "-a",
            "-n",
            "-m",
            "x",
        ],
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(s(&o).contains("refusing '-n'"), "{}", s(&o));
    // env vars
    let o = t.gg_env(
        &outside,
        &["commit", "-a", "-m", "x"],
        &[("GIT_DIR", &gd), ("GIT_WORK_TREE", &wt)],
    );
    assert!(s(&o).contains("blocked by hook '10-fail'"), "{}", s(&o));
    // and it really took the slow path: a rev-parse plus the exec
    let (o, calls) = t.counting(
        &outside,
        &["status", "--short"],
        &[("GIT_DIR", &gd), ("GIT_WORK_TREE", &wt)],
    );
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].starts_with("rev-parse"), "{calls:?}");
    let (_, calls) = t.counting(
        &t.repo,
        &["status"],
        &[("GIT_CEILING_DIRECTORIES", "/nonexistent")],
    );
    assert_eq!(calls.len(), 2, "{calls:?}");
}

#[test]
fn inner_repo_without_ah_git_is_passthrough() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1"); // outer repo enforces
    let inner = t.repo.join("vendor/inner");
    fs::create_dir_all(&inner).unwrap();
    t.real_in(&inner, &["init", "-q", "-b", "main"]);
    let (o, calls) = t.counting(&inner, &["commit", "--allow-empty", "-m", "inner"], &[]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(calls.len(), 1, "{calls:?}");
    // a repo whose `.git` is a file (submodule / separate git dir) is a boundary too
    let sep = t.root().join("sepgit");
    let inner2 = t.repo.join("vendor/inner2");
    fs::create_dir_all(&inner2).unwrap();
    t.real_in(
        &inner2,
        &[
            "init",
            "-q",
            "-b",
            "main",
            "--separate-git-dir",
            sep.to_str().unwrap(),
        ],
    );
    assert!(inner2.join(".git").is_file());
    let (o, calls) = t.counting(&inner2, &["commit", "--allow-empty", "-m", "inner"], &[]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(calls.len(), 1, "{calls:?}");
    // while the outer repo is still enforced
    t.write_untrusted("a.txt", "2\n");
    assert!(!t.gg(&["commit", "-a", "-m", "x"]).status.success());
}

#[test]
fn linked_worktree_fast_paths() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    t.real(&["add", "-f", ".ah-git"]);
    t.real(&["commit", "-q", "-m", "hooks"]);
    let wt = t.root().join("wt");
    t.real(&["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "f"]);
    assert!(wt.join(".git").is_file());
    let (o, calls) = t.counting(&wt, &["status", "--short"], &[]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(
        calls.len(),
        1,
        "read-only in a worktree with .ah-git: {calls:?}"
    );
    let o = t.gg_in(&wt, &["commit", "--allow-empty", "-m", "x"]);
    assert!(s(&o).contains("blocked by hook '10-fail'"), "{}", s(&o));
    // a worktree of a repo without .ah-git is passthrough
    let t2 = T::new();
    let wt2 = t2.root().join("wt2");
    t2.real(&["worktree", "add", "-q", wt2.to_str().unwrap(), "-b", "f"]);
    let (o, calls) = t2.counting(&wt2, &["commit", "--allow-empty", "-m", "x"], &[]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(calls.len(), 1, "{calls:?}");
}

#[test]
fn hooks_see_the_real_git_and_real_git_variable() {
    let t = T::new();
    let out = t.p("which.txt");
    let body = format!("{{ command -v git; echo \"$AH_GIT_REAL_GIT\"; git --version; }} >> {out}");
    t.hook("commit/10-which", &body);
    t.hook("tag/10-which", &body);
    t.write_untrusted("a.txt", "2\n");
    // explicit AH_GIT_REAL_GIT is used as given (on macOS the default would be the toolchain git)
    let env = [("AH_GIT_REAL_GIT", REAL)];
    assert!(t
        .gg_env(&t.repo, &["commit", "-a", "-m", "x"], &env)
        .status
        .success());
    assert!(t.gg_env(&t.repo, &["tag", "v1"], &env).status.success());
    let text = t.log("which.txt");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 6, "{text}");
    let real_bin = t
        .root()
        .join("state/ah-git/real-bin/git")
        .display()
        .to_string();
    for chunk in lines.chunks(3) {
        assert_eq!(
            chunk[0], real_bin,
            "git inside a hook is the private real-git link"
        );
        assert_eq!(chunk[1], REAL);
        assert!(chunk[2].starts_with("git version"), "{}", chunk[2]);
    }
    assert!(fs::symlink_metadata(&real_bin)
        .unwrap()
        .file_type()
        .is_symlink());
    let mode = std::os::unix::fs::MetadataExt::mode(
        &fs::metadata(t.root().join("state/ah-git/real-bin")).unwrap(),
    );
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn git_commit_inside_a_hook_still_runs_the_commit_hooks() {
    let t = T::new();
    t.hook(
        "commit/10-count",
        &format!("echo pre-commit >> {}", t.p("n.txt")),
    );
    // after the outer commit, a native hook makes one more commit with the (real) git on its PATH
    t.hook(
        "post-commit/10-nested",
        &format!(
            "[ -e {m} ] && exit 0; : > {m}; git commit --allow-empty -q -m inner",
            m = t.p("once")
        ),
    );
    t.write_untrusted("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "outer"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.commit_count(), 3, "outer + inner: {}", s(&o));
    assert_eq!(
        t.log("n.txt"),
        "pre-commit\npre-commit\n",
        "the commit hook ran for the inner commit too"
    );
}

#[test]
fn ah_git_real_git_pointing_at_ah_git_itself_is_rejected() {
    let t = T::new();
    let shim = t.root().join("shim/git");
    for bad in [BIN.to_string(), shim.display().to_string()] {
        let o = t.gg_env(
            &t.repo,
            &["rev-parse", "HEAD"],
            &[("AH_GIT_REAL_GIT", &bad)],
        );
        assert!(o.status.success(), "{bad}: {}", s(&o));
    }
}
