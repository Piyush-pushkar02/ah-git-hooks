//! Integration tests: machine-wide mode (`install-global`), where plain git reaches ah-git through
//! git's global `core.hooksPath`. All config is isolated in the test's temp dir.
#![allow(unused_imports)]

mod common;
use common::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

fn global_dir(t: &T) -> PathBuf {
    t.root().join("state/ah-git/global-hooks")
}

fn global_hooks_path(t: &T) -> String {
    let o = t.raw(&t.repo, &["config", "--global", "--get", "core.hooksPath"]);
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn install(t: &T) -> String {
    let o = t.ah(&["install-global"]);
    assert!(o.status.success(), "{}", s(&o));
    s(&o)
}

fn commit_raw(t: &T) -> std::process::Output {
    t.write_untrusted("a.txt", &format!("{}\n", rand_tag()));
    t.raw(&t.repo, &["commit", "-a", "-q", "-m", "x"])
}

fn rand_tag() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

#[test]
fn install_and_uninstall_round_trip_with_a_previous_global_hooks_path() {
    let t = T::new();
    // the user already had a global hooksPath with a hook
    let prev = t.root().join("userhooks");
    t.hook_in(
        &prev,
        "pre-commit",
        &format!("echo prev >> {}", t.p("order.txt")),
    );
    t.real(&[
        "config",
        "--global",
        "core.hooksPath",
        prev.to_str().unwrap(),
    ]);
    t.hook(
        "commit/10-mine",
        &format!("echo mine >> {}", t.p("order.txt")),
    );

    let out = install(&t);
    assert!(
        out.contains("saved the previous global core.hooksPath"),
        "{out}"
    );
    assert_eq!(global_hooks_path(&t), global_dir(&t).display().to_string());
    let canon_bin = fs::canonicalize(BIN).unwrap();
    for n in [
        "pre-commit",
        "pre-push",
        "commit-msg",
        "post-commit",
        "pre-rebase",
    ] {
        let link = global_dir(&t).join(n);
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "{n}"
        );
        assert_eq!(
            fs::canonicalize(&link).unwrap(),
            canon_bin,
            "{n} points at the ah-git binary"
        );
    }
    for hot in [
        "reference-transaction",
        "post-index-change",
        "fsmonitor-watchman",
        "p4-changelist",
        "sendemail-validate",
    ] {
        assert!(!global_dir(&t).join(hot).exists(), "{hot} is opt-in");
    }
    // idempotent, and the saved previous value survives a second run
    let again = install(&t);
    assert!(again.contains("already points there"), "{again}");

    // plain git: ah-git's hook first, then the previous global one
    let o = commit_raw(&t);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("order.txt"), "mine\nprev\n");

    let doc = s(&t.ah(&["doctor"]));
    assert!(doc.contains("global mode:   on"), "{doc}");
    assert!(doc.contains("previous global core.hooksPath"), "{doc}");

    let o = t.ah(&["uninstall-global"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(
        global_hooks_path(&t),
        prev.display().to_string(),
        "previous value restored"
    );
    assert!(!global_dir(&t).exists());
    assert!(s(&t.ah(&["doctor"])).contains("global mode:   off"));

    // and with nothing configured before, uninstall unsets the key
    let t2 = T::new();
    install(&t2);
    assert!(t2.ah(&["uninstall-global"]).status.success());
    assert_eq!(global_hooks_path(&t2), "");
}

#[test]
fn plain_git_runs_trusted_hooks_and_blocks_untrusted_ones() {
    let t = T::new();
    install(&t);
    t.hook("commit/10-fail", "echo hook-ran >&2; exit 1");
    let o = commit_raw(&t);
    assert!(!o.status.success(), "{}", s(&o));
    assert!(s(&o).contains("blocked by hook '10-fail'"), "{}", s(&o));
    assert_eq!(t.commit_count(), 1);

    // untrusted (changed): blocking event fails closed
    t.hook_raw("commit/20-new", "exit 0");
    let o = commit_raw(&t);
    assert!(!o.status.success());
    assert!(
        s(&o).contains("not trusted (changed)") && s(&o).contains("ah-git trust"),
        "{}",
        s(&o)
    );
    assert!(!s(&o).contains("hook-ran"));

    // a non-blocking event only warns, once, and the commit goes through
    let t2 = T::new();
    install(&t2);
    t2.hook_raw(
        "post-commit/10-x",
        &format!("echo ran >> {}", t2.p("post.txt")),
    );
    let o = commit_raw(&t2);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(s(&o).matches("warning: hooks in").count(), 1, "{}", s(&o));
    assert!(!t2.root().join("post.txt").exists());
}

#[test]
fn plain_git_chains_repo_originals_and_plain_repos_just_work() {
    let t = T::new();
    install(&t);
    // no .ah-git, but the repo's own hook
    t.hook_in(
        &t.repo.join(".git/hooks"),
        "pre-commit",
        &format!("echo own >> {}", t.p("own.txt")),
    );
    let o = commit_raw(&t);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("own.txt"), "own\n");
    fs::remove_file(t.repo.join(".git/hooks/pre-commit")).unwrap();
    // a failing original blocks
    t.hook_in(&t.repo.join(".git/hooks"), "pre-commit", "exit 3");
    assert!(!commit_raw(&t).status.success());
    fs::remove_file(t.repo.join(".git/hooks/pre-commit")).unwrap();
    // neither: plain git works
    assert!(commit_raw(&t).status.success());
}

#[test]
fn wrapper_and_global_mode_run_each_hook_exactly_once() {
    let t = T::new();
    install(&t);
    t.hook("commit/10-count", &format!("echo ah >> {}", t.p("n.txt")));
    t.hook_in(
        &t.repo.join(".git/hooks"),
        "pre-commit",
        &format!("echo orig >> {}", t.p("n.txt")),
    );
    t.write_untrusted("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-q", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(t.log("n.txt"), "ah\norig\n", "through the wrapper");
    fs::remove_file(t.root().join("n.txt")).unwrap();
    assert!(commit_raw(&t).status.success());
    assert_eq!(t.log("n.txt"), "ah\norig\n", "through plain git");
}

#[test]
fn doctor_reports_a_local_hooks_path_override() {
    let t = T::new();
    install(&t);
    assert!(s(&t.ah(&["doctor"])).contains("no local core.hooksPath"));
    t.real(&["config", "core.hooksPath", ".husky"]);
    let doc = s(&t.ah(&["doctor"]));
    assert!(
        doc.contains("core.hooksPath is .husky") && doc.contains("OVERRIDES"),
        "{doc}"
    );
}

#[test]
fn pre_push_stdin_arrives_intact_through_the_global_dispatcher() {
    let t = T::new();
    install(&t);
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
    t.hook(
        "push/10-rec",
        &format!(
            "cat > {}; echo \"$1\" > {}",
            t.p("stdin.txt"),
            t.p("arg.txt")
        ),
    );
    let o = t.raw(&t.repo, &["push", "-q", "origin", "main"]);
    assert!(o.status.success(), "{}", s(&o));
    let stdin = t.log("stdin.txt");
    let f: Vec<&str> = stdin.split_whitespace().collect();
    assert_eq!(f.len(), 4, "{stdin:?}");
    assert_eq!(f[0], "refs/heads/main");
    assert_eq!(f[3], "0".repeat(40));
    assert_eq!(t.log("arg.txt").trim(), "origin");
}

/// A counting stub as ah-git's real git: any git subprocess of a hook process shows up in the log.
fn stub_env(t: &T) -> (String, String) {
    let stub = t.root().join("stub-git.sh");
    let log = t.root().join("stub-git.log");
    fs::write(
        &stub,
        "#!/bin/sh\necho \"$*\" >> \"$AH_GIT_TEST_LOG\"\nexec /usr/bin/git \"$@\"\n",
    )
    .unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    let _ = fs::remove_file(&log);
    (stub.display().to_string(), log.display().to_string())
}

fn commit_raw_env(t: &T, env: &[(&str, &str)]) -> std::process::Output {
    t.write_untrusted("a.txt", &format!("{}\n", rand_tag()));
    t.raw_env(&t.repo, &["commit", "-a", "-q", "-m", "x"], env)
}

#[test]
fn the_native_check_spawns_no_git_when_nothing_applies() {
    let t = T::new();
    install(&t);
    let (stub, log) = stub_env(&t);
    let env = [
        ("AH_GIT_REAL_GIT", stub.as_str()),
        ("AH_GIT_TEST_LOG", log.as_str()),
    ];
    // hookless repo: many hook events fire, no git subprocess is ever started
    assert!(commit_raw_env(&t, &env).status.success());
    assert!(t
        .raw_env(&t.repo, &["checkout", "-q", "-b", "other"], &env)
        .status
        .success());
    assert_eq!(
        fs::read_to_string(&log).unwrap_or_default(),
        "",
        "zero git processes"
    );
    // a folder for the event hands over, and even then the context comes from the cwd, not git
    t.hook("commit/10-mark", &format!("echo ran >> {}", t.p("ran.txt")));
    assert!(commit_raw_env(&t, &env).status.success());
    assert_eq!(t.log("ran.txt"), "ran\n");
    assert_eq!(
        fs::read_to_string(&log).unwrap_or_default(),
        "",
        "no rev-parse either"
    );
    // so does an original hook of that name
    fs::remove_dir_all(t.repo.join(".ah-git")).unwrap();
    t.hook_in(
        &t.repo.join(".git/hooks"),
        "commit-msg",
        &format!("echo orig >> {}", t.p("ran.txt")),
    );
    assert!(commit_raw_env(&t, &env).status.success());
    assert_eq!(t.log("ran.txt"), "ran\norig\n");
}

#[test]
fn a_symlink_named_after_a_hook_runs_hook_mode() {
    let t = T::new();
    let dir = t.root().join("links");
    fs::create_dir_all(&dir).unwrap();
    let link = dir.join("pre-commit");
    std::os::unix::fs::symlink(BIN, &link).unwrap();
    t.hook("commit/10-fail", "echo failing >&2; exit 1");
    let mut c = Command::new(&link);
    t.envs(&mut c);
    let o = c.current_dir(&t.repo).output().unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", s(&o));
    assert!(
        s(&o).contains("blocked by hook '10-fail'") && s(&o).contains("failing"),
        "{}",
        s(&o)
    );
    // nothing to do: exit 0
    fs::remove_dir_all(t.repo.join(".ah-git")).unwrap();
    let mut c = Command::new(&link);
    t.envs(&mut c);
    assert!(c.current_dir(&t.repo).output().unwrap().status.success());
    // `ah-git hook <name>` still works
    t.hook("commit/10-fail", "exit 1");
    let o = t.ah(&["hook", "pre-commit"]);
    assert_eq!(o.status.code(), Some(1), "{}", s(&o));
}

#[test]
fn upgrading_from_script_dispatchers_replaces_them_with_symlinks() {
    let t = T::new();
    // an old-style script dispatcher in the global dir and in the repo dispatcher dir
    let old = "#!/bin/sh\n# generated by ah-git; do not edit\nexec '/gone/ah-git' hook pre-commit \"$@\"\n";
    fs::create_dir_all(global_dir(&t)).unwrap();
    fs::write(global_dir(&t).join("pre-commit"), old).unwrap();
    install(&t);
    let g = global_dir(&t).join("pre-commit");
    assert!(fs::symlink_metadata(&g).unwrap().file_type().is_symlink());
    t.hook("commit/10-count", &format!("echo ran >> {}", t.p("n.txt")));
    let rd = t.repo.join(".git/ah-git/hooks");
    fs::create_dir_all(&rd).unwrap();
    fs::write(rd.join("pre-commit"), old).unwrap();
    t.write_untrusted("a.txt", "2\n");
    assert!(t.gg(&["commit", "-a", "-q", "-m", "x"]).status.success());
    assert!(fs::symlink_metadata(rd.join("pre-commit"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(t.log("n.txt"), "ran\n");
    // an old script left as somebody's "original" is never chained into
    let t2 = T::new();
    install(&t2);
    t2.hook_in(
        &t2.repo.join(".git/hooks"),
        "pre-commit",
        "# generated by ah-git\nexit 9",
    );
    assert!(
        commit_raw(&t2).status.success(),
        "a leftover generated script is ours, not an original"
    );
}

#[test]
fn hot_hooks_are_opt_in_with_all_hooks() {
    let t = T::new();
    let out = install(&t);
    for hot in [
        "reference-transaction",
        "post-index-change",
        "fsmonitor-watchman",
        "p4-changelist",
        "p4-prepare-changelist",
        "p4-post-changelist",
        "p4-pre-submit",
        "sendemail-validate",
    ] {
        assert!(!global_dir(&t).join(hot).exists(), "{hot}");
        assert!(
            out.contains(hot),
            "the output lists the names left out: {out}"
        );
    }
    assert!(out.contains("--all-hooks"), "{out}");
    let all = t.ah(&["install-global", "--all-hooks"]);
    assert!(all.status.success(), "{}", s(&all));
    for n in [
        "reference-transaction",
        "post-index-change",
        "fsmonitor-watchman",
        "p4-changelist",
        "sendemail-validate",
        "pre-commit",
    ] {
        assert!(global_dir(&t).join(n).exists(), "{n}");
    }
    assert!(
        s(&t.ah(&["doctor"])).contains("global mode:   on")
            && s(&t.ah(&["doctor"])).contains("all hooks")
    );
    // going back to the default removes them again
    let out = install(&t);
    assert!(
        out.contains("removed dispatchers no longer wanted"),
        "{out}"
    );
    assert!(!global_dir(&t).join("reference-transaction").exists());
}

#[test]
fn doctor_warns_about_hooks_the_global_dir_does_not_cover() {
    let t = T::new();
    install(&t);
    t.hook_in(
        &t.repo.join(".git/hooks"),
        "reference-transaction",
        "exit 0",
    );
    t.hook("post-index-change/10-x", "exit 0");
    let doc = s(&t.ah(&["doctor"]));
    assert!(
        doc.contains("WARNING: global mode does not cover")
            && doc.contains("reference-transaction")
            && doc.contains("post-index-change"),
        "{doc}"
    );
    assert!(t.ah(&["install-global", "--all-hooks"]).status.success());
    assert!(!s(&t.ah(&["doctor"])).contains("WARNING: global mode does not cover"));
}

#[test]
fn a_linked_worktree_in_machine_wide_mode_runs_the_repo_hooks() {
    let t = T::new();
    install(&t);
    t.hook("commit/10-fail", "echo wt-hook >&2; exit 1");
    t.real(&["add", "-f", ".ah-git"]);
    t.real(&["commit", "-q", "--no-verify", "-m", "hooks"]); // real git is under machine-wide mode too
    let wt = t.root().join("wt");
    t.real(&["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "f"]);
    let o = t.raw(&wt, &["commit", "--allow-empty", "-q", "-m", "x"]);
    assert!(!o.status.success(), "{}", s(&o));
    assert!(
        s(&o).contains("wt-hook") && s(&o).contains("blocked by hook '10-fail'"),
        "{}",
        s(&o)
    );
}
