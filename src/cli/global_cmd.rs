//! `ah-git install-global` / `uninstall-global`: machine-wide mode through git's global
//! `core.hooksPath`.

use crate::{global, realgit};
use std::path::{Path, PathBuf};

fn global_value(real: &Path) -> Option<String> {
    realgit::query(
        real,
        &[],
        &[
            "config",
            "--global",
            "--type=path",
            "--get",
            "core.hooksPath",
        ],
    )
    .filter(|v| !v.is_empty())
}

fn same(a: &Path, b: &Path) -> bool {
    a == b
        || std::fs::canonicalize(a)
            .ok()
            .is_some_and(|x| Some(x) == std::fs::canonicalize(b).ok())
}

fn set_global(real: &Path, value: Option<&str>) -> Result<(), String> {
    let mut c = std::process::Command::new(real);
    c.args(["config", "--global"]);
    match value {
        Some(v) => c.args(["core.hooksPath", v]),
        None => c.args(["--unset", "core.hooksPath"]),
    };
    let st = c.status().map_err(|e| e.to_string())?;
    // `--unset` of a missing key exits 5: fine
    if st.success() || (value.is_none() && st.code() == Some(5)) {
        Ok(())
    } else {
        Err(format!("git config --global failed ({st})"))
    }
}

fn origin(real: &Path) -> String {
    realgit::query(
        real,
        &[],
        &[
            "config",
            "--global",
            "--show-origin",
            "--get",
            "core.hooksPath",
        ],
    )
    .and_then(|l| {
        l.split('\t')
            .next()
            .map(|s| s.trim_start_matches("file:").to_string())
    })
    .unwrap_or_else(|| "the global git config".into())
}

pub fn install_global(args: &[std::ffi::OsString]) -> i32 {
    let mut all = false;
    for a in args {
        if a == "--all-hooks" {
            all = true;
        } else {
            eprintln!(
                "ah-git: unknown argument {}\nusage: ah-git install-global [--all-hooks]",
                a.to_string_lossy()
            );
            return 2;
        }
    }
    let go = || -> Result<(), String> {
        let real = realgit::find();
        let dir = global::hooks_dir()
            .ok_or("cannot locate the state dir (set HOME or XDG_STATE_HOME)")?;
        let exe = realgit::self_exe().ok_or("cannot determine own path")?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let current = global_value(&real);
        let already = current.as_deref().is_some_and(|c| same(Path::new(c), &dir));
        let mut previous = global::previous_dir();
        let mut notes = Vec::new();
        if !already {
            previous = current.as_ref().map(PathBuf::from);
            if let Some(c) = &current {
                notes.push(format!("saved the previous global core.hooksPath ({c}); it keeps running after ah-git's hooks"));
            }
        }
        // the state file must exist before any hook can run (it names the previous directory)
        global::save_state(previous.as_deref().map(|p| p.to_str().unwrap_or("")), all)?;
        let removed = global::write_dispatchers(&dir, &exe, all)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let covered = global::covered_names(all);
        println!(
            "linked {} dispatchers in {} -> {}",
            covered.len(),
            dir.display(),
            exe.display()
        );
        if !removed.is_empty() {
            println!(
                "removed dispatchers no longer wanted: {}",
                removed.join(", ")
            );
        }
        if already {
            println!("global core.hooksPath already points there: nothing else changed");
        } else {
            set_global(&real, Some(&dir.to_string_lossy()))?;
            println!(
                "set core.hooksPath = {} in {}",
                dir.display(),
                origin(&real)
            );
        }
        for n in notes {
            println!("{n}");
        }
        if !all {
            println!(
                "not covered (each dispatcher call is a process start and these fire many times per command): {}\n\
                 a repo's own .git/hooks/<name> or an .ah-git/<name>/ folder for these will not run through plain git; use `ah-git install-global --all-hooks` to include them",
                global::HOT.join(", ")
            );
        }
        println!("note: --no-verify, `-c core.hooksPath=...` and repos with their own core.hooksPath still bypass this; see docs/how-it-works.md");
        Ok(())
    };
    match go() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("ah-git: {e}");
            1
        }
    }
}

pub fn uninstall_global() -> i32 {
    let go = || -> Result<(), String> {
        let real = realgit::find();
        let dir = global::hooks_dir()
            .ok_or("cannot locate the state dir (set HOME or XDG_STATE_HOME)")?;
        let current = global_value(&real);
        let ours = current.as_deref().is_some_and(|c| same(Path::new(c), &dir));
        if ours {
            match global::previous_dir() {
                Some(p) => {
                    set_global(&real, Some(&p.to_string_lossy()))?;
                    println!(
                        "restored core.hooksPath = {} in {}",
                        p.display(),
                        origin(&real)
                    );
                }
                None => {
                    set_global(&real, None)?;
                    println!("unset the global core.hooksPath");
                }
            }
        } else if let Some(c) = current {
            println!("global core.hooksPath is {c}, not ah-git's: left unchanged");
        } else {
            println!("global core.hooksPath is not set: nothing to restore");
        }
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            println!("removed {}", dir.display());
        }
        global::remove_state();
        Ok(())
    };
    match go() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("ah-git: {e}");
            1
        }
    }
}
