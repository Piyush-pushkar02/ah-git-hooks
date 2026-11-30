//! Parsing of git's command line: global options, subcommand, hook-skipping
//! flags and alias expansion.

use std::ffi::{OsStr, OsString};

/// Result of scanning git's global options.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    /// Index (into the argument list) of the subcommand, if there is one.
    pub sub_idx: Option<usize>,
    /// Global options (in order) that decide *which repository / config* git sees:
    /// `-C`, `-c`, `--git-dir`, `--work-tree`, `--config-env`. Used for internal queries.
    pub query_opts: Vec<OsString>,
    /// `--ah-skip` seen before the subcommand (wrapper-only option; stripped before git sees it).
    pub skip_present: bool,
    /// Its reason (`None` when the value is missing).
    pub skip_reason: Option<String>,
    /// Argument index ranges `[start, end)` that make up the `--ah-skip` option(s).
    pub skip_ranges: Vec<(usize, usize)>,
}

/// Remove the given index ranges from `args`.
pub fn strip_ranges(args: &[OsString], ranges: &[(usize, usize)]) -> Vec<OsString> {
    args.iter()
        .enumerate()
        .filter(|(i, _)| !ranges.iter().any(|(s, e)| i >= s && i < e))
        .map(|(_, a)| a.clone())
        .collect()
}

pub fn lossy(s: &OsStr) -> String {
    s.to_string_lossy().into_owned()
}

/// Global options that take the next argument as their value (when not given as `--opt=value`).
const GLOBAL_WITH_VALUE: &[&str] = &[
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--super-prefix",
    "--config-env",
    "--attr-source",
];
/// The subset of those that influence repository discovery / configuration.
const QUERY_OPTS: &[&str] = &["-C", "-c", "--git-dir", "--work-tree", "--config-env"];

pub fn parse_global(args: &[OsString]) -> Parsed {
    let mut p = Parsed::default();
    let mut i = 0;
    while i < args.len() {
        let a = lossy(&args[i]);
        if !a.starts_with('-') || a == "-" {
            p.sub_idx = Some(i);
            return p;
        }
        if a == "--ah-skip" {
            p.skip_present = true;
            // Only `--ah-skip=<reason>` is accepted; the bare form is an error, and it must not
            // swallow the following argument.
            p.skip_reason = None;
            p.skip_ranges.push((i, i + 1));
            i += 1;
            continue;
        }
        if let Some(r) = a.strip_prefix("--ah-skip=") {
            p.skip_present = true;
            p.skip_reason = Some(r.to_string());
            p.skip_ranges.push((i, i + 1));
            i += 1;
            continue;
        }
        if GLOBAL_WITH_VALUE.contains(&a.as_str()) {
            if QUERY_OPTS.contains(&a.as_str()) {
                p.query_opts.push(args[i].clone());
                if let Some(v) = args.get(i + 1) {
                    p.query_opts.push(v.clone());
                }
            }
            i += 2;
            continue;
        }
        if let Some((name, _)) = a.split_once('=') {
            if QUERY_OPTS.contains(&name) {
                p.query_opts.push(args[i].clone());
            }
        }
        // Any other option (including `--exec-path[=..]`, `--bare`, `-p`, `--no-pager`) is valueless.
        i += 1;
    }
    p
}

/// Subcommands whose hook-skipping flags we police.
pub const CHECKED: &[&str] = &[
    "commit",
    "push",
    "merge",
    "am",
    "rebase",
    "cherry-pick",
    "revert",
    "pull",
];

/// Common builtins: never aliases (git does not allow aliases to shadow builtins).
const COMMON_BUILTINS: &[&str] = &[
    "status",
    "log",
    "diff",
    "add",
    "show",
    "branch",
    "checkout",
    "switch",
    "fetch",
    "clone",
    "init",
    "config",
    "tag",
    "stash",
    "reset",
    "restore",
    "rm",
    "mv",
    "remote",
    "describe",
    "blame",
    "grep",
    "ls-files",
    "ls-tree",
    "rev-parse",
    "rev-list",
    "worktree",
    "cat-file",
    "help",
    "version",
    "clean",
    "gc",
    "bisect",
    "submodule",
    "reflog",
    "apply",
    "format-patch",
    "show-ref",
    "update-ref",
    "fsck",
    "shortlog",
    "notes",
    "archive",
    "bundle",
];

pub fn is_builtin(sub: &str) -> bool {
    CHECKED.contains(&sub) || COMMON_BUILTINS.contains(&sub)
}

/// Long options (without `=`) that consume the next argument, per subcommand.
fn long_takes_value(sub: &str, name: &str) -> bool {
    let list: &[&str] = match sub {
        "commit" => &[
            "--message",
            "--file",
            "--author",
            "--date",
            "--reuse-message",
            "--reedit-message",
            "--template",
            "--cleanup",
            "--fixup",
            "--squash",
            "--trailer",
            "--pathspec-from-file",
        ],
        "push" => &["--push-option", "--repo", "--receive-pack", "--exec"],
        "merge" | "pull" => &[
            "--strategy",
            "--strategy-option",
            "--message",
            "--file",
            "--into-name",
            "--cleanup",
        ],
        "rebase" => &[
            "--strategy",
            "--strategy-option",
            "--exec",
            "--onto",
            "--whitespace",
        ],
        "cherry-pick" | "revert" => &["--mainline", "--strategy", "--strategy-option"],
        "am" => &["--whitespace", "--directory", "--exclude", "--include"],
        _ => &[],
    };
    list.contains(&name)
}

/// Short options that consume the rest of the cluster or, when nothing follows, the next argument.
fn short_takes_value(sub: &str, c: char) -> bool {
    match sub {
        "commit" => "mFCct".contains(c),
        "push" => c == 'o',
        "merge" | "pull" => "mFsX".contains(c),
        "rebase" => "sxXC".contains(c),
        "cherry-pick" | "revert" => "msX".contains(c),
        "am" => "pC".contains(c),
        _ => false,
    }
}

/// Short options that take an optional value glued to them (`-S<keyid>`, `-u<mode>`): they swallow
/// the rest of the cluster but never the next argument.
fn short_optional_glued(sub: &str, c: char) -> bool {
    sub == "commit" && "Su".contains(c)
}

/// Does `a` abbreviate `--no-verify` the way git's option parser would accept (>= `--no-v`)?
pub fn is_no_verify(a: &str) -> bool {
    a.len() >= "--no-v".len() && "--no-verify".starts_with(a)
}

/// Returns the offending flag if `args` (everything after the subcommand) skips hooks.
pub fn skip_flag(sub: &str, args: &[String]) -> Option<String> {
    if !CHECKED.contains(&sub) {
        return None;
    }
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        i += 1;
        if a == "--" {
            return None;
        }
        if let Some(long) = a.strip_prefix("--") {
            if is_no_verify(a) {
                return Some(a.to_string());
            }
            if !long.contains('=') && long_takes_value(sub, a) {
                i += 1;
            }
            continue;
        }
        if a.starts_with('-') && a.len() > 1 {
            let cluster: Vec<char> = a[1..].chars().collect();
            let mut k = 0;
            while k < cluster.len() {
                let c = cluster[k];
                if sub == "commit" && c == 'n' {
                    return Some("-n".to_string());
                }
                if short_optional_glued(sub, c) {
                    break;
                }
                if short_takes_value(sub, c) {
                    if k + 1 == cluster.len() {
                        i += 1; // value is the next argument
                    }
                    break; // otherwise the rest of the cluster is the value
                }
                k += 1;
            }
        }
    }
    None
}

#[derive(Debug, PartialEq, Eq)]
pub struct Resolved {
    pub sub: String,
    /// Arguments after the (resolved) subcommand: alias-expanded words followed by the user's own.
    pub args: Vec<String>,
    /// True when the name is a shell alias (`!...`), which we leave alone.
    pub shell_alias: bool,
}

pub const MAX_ALIAS_DEPTH: usize = 5;

/// Resolve aliases using `lookup(name) -> alias value`. Non-shell aliases are expanded.
pub fn resolve_alias(
    sub: &str,
    rest: &[String],
    lookup: &mut dyn FnMut(&str) -> Option<String>,
) -> Resolved {
    let mut sub = sub.to_string();
    let mut args = rest.to_vec();
    for _ in 0..MAX_ALIAS_DEPTH {
        if is_builtin(&sub) {
            break;
        }
        let Some(value) = lookup(&sub) else { break };
        let value = value.trim().to_string();
        if value.starts_with('!') {
            return Resolved {
                sub,
                args,
                shell_alias: true,
            };
        }
        let Ok(words) = shell_words::split(&value) else {
            break;
        };
        let os: Vec<OsString> = words.iter().map(OsString::from).collect();
        let Some(idx) = parse_global(&os).sub_idx else {
            break;
        };
        let mut new_args: Vec<String> = words[idx + 1..].to_vec();
        new_args.extend(args);
        sub = words[idx].clone();
        args = new_args;
    }
    Resolved {
        sub,
        args,
        shell_alias: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }
    fn st(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn global_options_are_skipped() {
        let p = parse_global(&os(&[
            "-C",
            "/x",
            "-c",
            "a=b",
            "--no-pager",
            "commit",
            "-m",
            "x",
        ]));
        assert_eq!(p.sub_idx, Some(5));
        assert_eq!(p.query_opts, os(&["-C", "/x", "-c", "a=b"]));
    }

    #[test]
    fn equals_forms_and_valueless() {
        let p = parse_global(&os(&[
            "--git-dir=/g",
            "--exec-path",
            "--namespace",
            "n",
            "--bare",
            "push",
        ]));
        assert_eq!(p.sub_idx, Some(5));
        assert_eq!(p.query_opts, os(&["--git-dir=/g"]));
        let p = parse_global(&os(&[
            "--work-tree",
            "w",
            "--super-prefix",
            "s",
            "--config-env",
            "a=B",
            "--attr-source",
            "t",
            "log",
        ]));
        assert_eq!(p.sub_idx, Some(8));
        assert_eq!(
            p.query_opts,
            os(&["--work-tree", "w", "--config-env", "a=B"])
        );
    }

    #[test]
    fn ah_skip_is_a_wrapper_option() {
        let args = os(&["--ah-skip=hotfix, ci red", "-C", "/x", "commit", "-m", "x"]);
        let p = parse_global(&args);
        assert!(p.skip_present);
        assert_eq!(p.skip_reason.as_deref(), Some("hotfix, ci red"));
        assert_eq!(p.sub_idx, Some(3));
        assert_eq!(
            strip_ranges(&args, &p.skip_ranges),
            os(&["-C", "/x", "commit", "-m", "x"])
        );
        // the bare form has no reason and does not swallow the next argument
        let args = os(&["--ah-skip", "commit"]);
        let p = parse_global(&args);
        assert!(p.skip_present && p.skip_reason.is_none());
        assert_eq!(p.sub_idx, Some(1));
        let p = parse_global(&os(&["--ah-skip"]));
        assert!(p.skip_present && p.skip_reason.is_none());
        // after the subcommand it is an ordinary argument
        assert!(!parse_global(&os(&["commit", "--ah-skip=x"])).skip_present);
    }

    #[test]
    fn no_subcommand() {
        assert_eq!(parse_global(&os(&["--version"])).sub_idx, None);
        assert_eq!(parse_global(&os(&[])).sub_idx, None);
    }

    #[test]
    fn no_verify_variants() {
        for a in [
            "--no-verify",
            "--no-verif",
            "--no-veri",
            "--no-ver",
            "--no-ve",
            "--no-v",
        ] {
            assert_eq!(
                skip_flag("commit", &st(&["-m", "x", a])),
                Some(a.to_string()),
                "{a}"
            );
            assert_eq!(skip_flag("push", &st(&[a])), Some(a.to_string()), "{a}");
        }
        for a in [
            "--no-",
            "--no-verify-signatures",
            "--verify",
            "--no-verbose",
        ] {
            assert_eq!(skip_flag("merge", &st(&[a])), None, "{a}");
        }
        for sub in ["merge", "am", "rebase", "cherry-pick", "revert", "pull"] {
            assert!(skip_flag(sub, &st(&["--no-verify"])).is_some(), "{sub}");
        }
        assert_eq!(skip_flag("status", &st(&["--no-verify"])), None);
    }

    #[test]
    fn short_n_only_for_commit() {
        assert!(skip_flag("commit", &st(&["-n"])).is_some());
        assert!(skip_flag("commit", &st(&["-an"])).is_some());
        assert!(skip_flag("commit", &st(&["-anm", "x"])).is_some());
        assert!(skip_flag("commit", &st(&["-nm", "x"])).is_some());
        assert!(skip_flag("commit", &st(&["-vn"])).is_some());
        assert_eq!(skip_flag("push", &st(&["-n"])), None);
        assert_eq!(skip_flag("merge", &st(&["-n"])), None);
        assert_eq!(skip_flag("pull", &st(&["-n"])), None);
    }

    #[test]
    fn value_taking_short_flags_do_not_false_positive() {
        assert_eq!(skip_flag("commit", &st(&["-m", "n"])), None);
        assert_eq!(skip_flag("commit", &st(&["-mnote"])), None);
        assert_eq!(skip_flag("commit", &st(&["-am", "n"])), None);
        assert_eq!(skip_flag("commit", &st(&["-amn"])), None);
        assert_eq!(skip_flag("commit", &st(&["-m", "--no-verify"])), None);
        assert_eq!(skip_flag("commit", &st(&["-F", "-n", "-a"])), None);
        assert_eq!(skip_flag("commit", &st(&["-Sn"])), None);
        assert_eq!(skip_flag("commit", &st(&["--message", "-n"])), None);
        assert_eq!(skip_flag("commit", &st(&["--message=-n"])), None);
        // ...but a flag after the value is still seen
        assert!(skip_flag("commit", &st(&["-m", "x", "-n"])).is_some());
        assert!(skip_flag("commit", &st(&["-am", "x", "--no-verify"])).is_some());
    }

    #[test]
    fn double_dash_stops_scanning() {
        assert_eq!(
            skip_flag("commit", &st(&["-m", "x", "--", "-n", "--no-verify"])),
            None
        );
        assert!(skip_flag("commit", &st(&["-n", "--"])).is_some());
    }

    #[test]
    fn alias_expansion() {
        let mut look = |n: &str| match n {
            "ci" => Some("commit --no-verify".to_string()),
            "cim" => Some("ci -m 'a b'".to_string()),
            "sh" => Some("!echo hi".to_string()),
            "loop" => Some("loop2".to_string()),
            "loop2" => Some("loop".to_string()),
            _ => None,
        };
        let r = resolve_alias("ci", &st(&["-a"]), &mut look);
        assert_eq!(r.sub, "commit");
        assert_eq!(r.args, st(&["--no-verify", "-a"]));
        let r = resolve_alias("cim", &[], &mut look);
        assert_eq!(r.sub, "commit");
        assert_eq!(r.args, st(&["--no-verify", "-m", "a b"]));
        let r = resolve_alias("sh", &[], &mut look);
        assert!(r.shell_alias);
        let r = resolve_alias("loop", &[], &mut look); // bounded
        assert!(!r.shell_alias);
        let r = resolve_alias("status", &[], &mut look);
        assert_eq!(r.sub, "status");
    }
}
