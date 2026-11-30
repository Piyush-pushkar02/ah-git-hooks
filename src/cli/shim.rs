//! `ah-git install-shim` / `uninstall-shim`: manage a `git` symlink that points at ah-git.

use crate::realgit;
use std::ffi::OsString;
use std::path::PathBuf;

fn shim_dir(args: &[OsString]) -> Result<PathBuf, String> {
    let mut it = args.iter();
    let mut dir = None;
    while let Some(a) = it.next() {
        if a == "--dir" {
            dir = Some(PathBuf::from(it.next().ok_or("--dir needs a value")?));
        } else {
            return Err(format!("unknown argument {}", a.to_string_lossy()));
        }
    }
    match dir {
        Some(d) => Ok(d),
        None => std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(".local/bin"))
            .ok_or_else(|| "HOME is not set; pass --dir".to_string()),
    }
}

pub fn install_shim(args: &[OsString]) -> i32 {
    let go = || -> Result<(), String> {
        let dir = shim_dir(args)?;
        let me = realgit::self_exe().ok_or("cannot determine own path")?;
        let link = dir.join("git");
        match std::fs::symlink_metadata(&link) {
            Ok(m) if m.file_type().is_symlink() => {
                std::fs::remove_file(&link).map_err(|e| e.to_string())?;
            }
            Ok(_) => {
                return Err(format!(
                    "{} exists and is not a symlink; refusing to overwrite",
                    link.display()
                ))
            }
            Err(_) => {}
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink(&me, &link).map_err(|e| e.to_string())?;
        println!("{} -> {}", link.display(), me.display());
        println!("make sure this directory comes first in PATH, e.g. add to your shell rc:");
        println!("  export PATH=\"{}:$PATH\"", dir.display());
        Ok(())
    };
    report(go())
}

pub fn uninstall_shim(args: &[OsString]) -> i32 {
    let go = || -> Result<(), String> {
        let link = shim_dir(args)?.join("git");
        let m = std::fs::symlink_metadata(&link)
            .map_err(|_| format!("{} does not exist", link.display()))?;
        if !m.file_type().is_symlink() {
            return Err(format!(
                "{} is not a symlink; refusing to remove it",
                link.display()
            ));
        }
        if std::fs::canonicalize(&link).ok() != realgit::self_exe() {
            return Err(format!(
                "{} does not point at ah-git; refusing to remove it",
                link.display()
            ));
        }
        std::fs::remove_file(&link).map_err(|e| e.to_string())?;
        println!("removed {}", link.display());
        Ok(())
    };
    report(go())
}

fn report(r: Result<(), String>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("ah-git: {e}");
            1
        }
    }
}
