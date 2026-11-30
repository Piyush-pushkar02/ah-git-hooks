//! Integration tests: `git --ah-skip=<reason> ...`, the explicit and logged bypass.
#![allow(unused_imports)]

mod common;
use common::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

fn skip_log(t: &T) -> String {
    fs::read_to_string(t.root().join("state/ah-git/skip.log")).unwrap_or_default()
}

fn tokens(t: &T) -> usize {
    fs::read_dir(t.root().join("state/ah-git/skip-tokens"))
        .map(|d| d.count())
        .unwrap_or(0)
}

#[test]
fn a_reason_is_required() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    for args in [
        vec!["--ah-skip=", "commit", "--allow-empty", "-m", "x"],
        vec!["--ah-skip=ab", "commit", "--allow-empty", "-m", "x"],
        vec!["--ah-skip=   ", "commit", "--allow-empty", "-m", "x"],
        vec!["--ah-skip"],
        vec!["--ah-skip", "commit", "--allow-empty", "-m", "x"],
        vec![
            "--ah-skip",
            "a real reason",
            "commit",
            "--allow-empty",
            "-m",
            "x",
        ],
    ] {
        let o = t.gg(&args);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", s(&o));
        assert!(s(&o).contains("--ah-skip needs a reason"), "{}", s(&o));
    }
    assert_eq!(skip_log(&t), "");
    assert_eq!(t.commit_count(), 1);
}

#[test]
fn skip_lets_a_failing_hook_through_and_is_logged_once() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    t.hook_in(
        &t.repo.join(".git/hooks"),
        "pre-commit",
        &format!("echo orig >> {}", t.p("orig.txt")),
    );
    t.write_untrusted("a.txt", "2\n");
    assert!(!t.gg(&["commit", "-a", "-m", "x"]).status.success());
    let o = t.gg(&["--ah-skip=hotfix, CI is red", "commit", "-a", "-m", "x y"]);
    assert!(o.status.success(), "{}", s(&o));
    assert!(
        s(&o).contains("hooks skipped for 'git commit' (reason: hotfix, CI is red); logged to"),
        "{}",
        s(&o)
    );
    assert_eq!(t.commit_count(), 2);
    assert_eq!(
        t.log("orig.txt").lines().count(),
        1,
        "the blocked attempt stopped before chaining; the skipped run chains the original hook"
    );
    let log = skip_log(&t);
    assert_eq!(log.lines().count(), 1, "{log}");
    let f: Vec<&str> = log.trim_end().split('\t').collect();
    assert_eq!(f.len(), 5, "{log}");
    assert!(f[0].ends_with('Z') && f[0].len() == 20, "{}", f[0]);
    assert_eq!(f[1], t.repo.to_str().unwrap());
    assert_eq!(f[2], "git commit -a -m 'x y'");
    assert_eq!(f[3], "hotfix, CI is red");
    assert!(!f[4].is_empty());
    assert_eq!(tokens(&t), 0, "the token is gone after the command");
    // the two-argument form
    t.write_untrusted("a.txt", "3\n");
    assert!(t
        .gg(&["--ah-skip=again, urgent", "commit", "-a", "-m", "y"])
        .status
        .success());
    assert_eq!(skip_log(&t).lines().count(), 2);
    // ah-git skips
    let all = s(&t.ah(&["skips"]));
    assert!(
        all.contains("hotfix, CI is red") && all.contains("again, urgent"),
        "{all}"
    );
    let one = s(&t.ah(&["skips", "-n", "1"]));
    assert!(
        one.contains("again, urgent") && !one.contains("hotfix"),
        "{one}"
    );
    let repo_only = s(&t.ah(&["skips", "--repo"]));
    assert!(repo_only.contains("hotfix"), "{repo_only}");
    let other = T::new();
    // different state dir: nothing there
    assert!(s(&other.ah(&["skips"])).contains("no skips recorded"));
}

#[test]
fn skip_token_exists_during_the_command_with_mode_0600() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    let dir = t.root().join("state/ah-git/skip-tokens");
    t.hook_in(
        &t.repo.join(".git/hooks"),
        "pre-commit",
        &format!(
            "echo \"$AH_GIT_SKIP_TOKEN\" > {}; ls -l {}/\"$AH_GIT_SKIP_TOKEN\" > {}",
            t.p("tok.txt"),
            dir.display(),
            t.p("ls.txt")
        ),
    );
    t.write_untrusted("a.txt", "2\n");
    assert!(t
        .gg(&["--ah-skip=check token", "commit", "-a", "-m", "x"])
        .status
        .success());
    let id = t.log("tok.txt").trim().to_string();
    assert_eq!(id.len(), 32, "128-bit hex id");
    assert!(
        t.log("ls.txt").starts_with("-rw-------"),
        "{}",
        t.log("ls.txt")
    );
    assert!(!dir.join(&id).exists());
}

#[test]
fn no_verify_is_still_refused_and_points_at_skip() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    let o = t.gg(&[
        "--ah-skip=because",
        "commit",
        "--no-verify",
        "--allow-empty",
        "-m",
        "x",
    ]);
    assert_eq!(o.status.code(), Some(1), "{}", s(&o));
    assert!(
        s(&o).contains("refusing '--no-verify'") && s(&o).contains("--ah-skip"),
        "{}",
        s(&o)
    );
    let o = t.gg(&["commit", "--no-verify", "--allow-empty", "-m", "x"]);
    assert!(
        s(&o).contains("--ah-skip"),
        "the ordinary refusal points at it too: {}",
        s(&o)
    );
    assert_eq!(skip_log(&t), "");
}

#[test]
fn allow_skip_false_refuses_and_global_overrides_repo() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    t.write(".ah-git/config.toml", "[settings]\nallow_skip = false\n");
    let o = t.gg(&["--ah-skip=nope", "commit", "--allow-empty", "-m", "x"]);
    assert_eq!(o.status.code(), Some(1), "{}", s(&o));
    assert!(
        s(&o).contains("--ah-skip is disabled") && s(&o).contains(".ah-git/config.toml"),
        "{}",
        s(&o)
    );
    assert_eq!(skip_log(&t), "");

    // repo says true, the user's global config says false: the global one wins
    let t2 = T::new();
    t2.hook("commit/10-fail", "exit 1");
    t2.write(".ah-git/config.toml", "[settings]\nallow_skip = true\n");
    fs::create_dir_all(t2.root().join("xdg/ah-git")).unwrap();
    fs::write(
        t2.root().join("xdg/ah-git/config.toml"),
        "[settings]\nallow_skip = false\n",
    )
    .unwrap();
    let o = t2.gg(&["--ah-skip=nope", "commit", "--allow-empty", "-m", "x"]);
    assert_eq!(o.status.code(), Some(1), "{}", s(&o));
    assert!(s(&o).contains("xdg/ah-git/config.toml"), "{}", s(&o));
}

#[test]
fn the_environment_variable_alone_never_skips() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    t.write_untrusted("a.txt", "2\n");
    let fake = "0123456789abcdef0123456789abcdef";
    // through the wrapper
    let o = t.gg_env(
        &t.repo,
        &["commit", "-a", "-m", "x"],
        &[("AH_GIT_SKIP_TOKEN", fake)],
    );
    assert!(!o.status.success(), "{}", s(&o));
    // a token file for the right repo that has expired does not count either
    let dir = t.root().join("state/ah-git/skip-tokens");
    fs::create_dir_all(&dir).unwrap();
    let common = fs::canonicalize(t.repo.join(".git")).unwrap();
    fs::write(
        dir.join(fake),
        format!("pid=1\ncommon={}\nexpires=1\n", common.display()),
    )
    .unwrap();
    let o = t.gg_env(
        &t.repo,
        &["commit", "-a", "-m", "x"],
        &[("AH_GIT_SKIP_TOKEN", fake)],
    );
    assert!(!o.status.success(), "{}", s(&o));
    // and a token for another repository does not count
    fs::write(
        dir.join(fake),
        "pid=1\ncommon=/somewhere/else/.git\nexpires=99999999999\n",
    )
    .unwrap();
    let o = t.gg_env(
        &t.repo,
        &["commit", "-a", "-m", "x"],
        &[("AH_GIT_SKIP_TOKEN", fake)],
    );
    assert!(!o.status.success(), "{}", s(&o));
    // plain git in machine-wide mode, same story
    assert!(t.ah(&["install-global"]).status.success());
    let mut c = Command::new(REAL);
    t.envs(&mut c);
    let o = c
        .args(["commit", "-a", "-q", "-m", "x"])
        .env("AH_GIT_SKIP_TOKEN", fake)
        .current_dir(&t.repo)
        .output()
        .unwrap();
    assert!(!o.status.success(), "{}", s(&o));
    assert_eq!(t.commit_count(), 1);
}

#[test]
fn skip_works_in_an_untrusted_repo_and_never_reaches_real_git() {
    let t = T::new();
    t.hook_raw("commit/10-fail", "exit 1"); // untrusted
    t.write_untrusted("a.txt", "2\n");
    assert_eq!(t.gg(&["commit", "-a", "-m", "x"]).status.code(), Some(1));
    let (o, calls) = t.counting(
        &t.repo,
        &["--ah-skip=untrusted ok", "commit", "-a", "-q", "-m", "x"],
        &[],
    );
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(skip_log(&t).lines().count(), 1);
    assert!(calls.iter().all(|c| !c.contains("ah-skip")), "{calls:?}");
    assert!(calls.iter().any(|c| c.contains("commit")), "{calls:?}");
    assert_eq!(t.commit_count(), 2);
}

#[test]
fn without_any_hooks_the_option_is_just_stripped() {
    let t = T::new(); // no .ah-git, no global root
    let (o, calls) = t.counting(
        &t.repo,
        &["--ah-skip=no hooks here", "status", "--short"],
        &[],
    );
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(calls, vec!["status --short"], "{calls:?}");
    assert_eq!(
        skip_log(&t),
        "",
        "nothing was skipped, so nothing is logged"
    );
    let (o, calls) = t.counting(
        &t.repo,
        &[
            "--ah-skip=no hooks here too",
            "commit",
            "--allow-empty",
            "-q",
            "-m",
            "x",
        ],
        &[],
    );
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(calls.len(), 1);
    assert!(!calls[0].contains("ah-skip"));
    assert_eq!(skip_log(&t), "");
}

#[test]
fn skip_in_machine_wide_mode_reaches_the_dispatcher_through_the_token() {
    let t = T::new();
    t.hook("commit/10-fail", "exit 1");
    assert!(t.ah(&["install-global"]).status.success());
    t.hook_in(
        &t.repo.join(".git/hooks"),
        "pre-commit",
        &format!("echo orig >> {}", t.p("orig.txt")),
    );
    t.write_untrusted("a.txt", "2\n");
    let o = t.gg(&["--ah-skip=machine wide", "commit", "-a", "-q", "-m", "x"]);
    assert!(o.status.success(), "{}", s(&o));
    assert_eq!(
        t.log("orig.txt"),
        "orig\n",
        "original hook ran exactly once"
    );
}

#[test]
fn the_bare_option_is_refused_and_forwards_or_swallows_nothing() {
    let t = T::new();
    for args in [
        vec!["--ah-skip", "status"],
        vec!["--ah-skip", "some reason", "status"],
        vec!["--ah-skip"],
    ] {
        let (o, calls) = t.counting(&t.repo, &args, &[]);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", s(&o));
        assert!(
            s(&o).contains("--ah-skip=<reason>") && s(&o).contains("not accepted"),
            "{}",
            s(&o)
        );
        assert!(calls.is_empty(), "git was never started: {calls:?}");
    }
    assert_eq!(skip_log(&t), "");
}
