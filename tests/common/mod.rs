//! Shared helpers for the integration tests: throwaway repos, env isolation, hook writers.
#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub const BIN: &str = env!("CARGO_BIN_EXE_ah-git");
pub const REAL: &str = "/usr/bin/git";

pub struct T {
    pub tmp: tempfile::TempDir,
    pub repo: PathBuf,
}

pub fn s(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

impl T {
    pub fn new() -> T {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(root.join("shim")).unwrap();
        symlink(BIN, root.join("shim/git")).unwrap();
        let repo = root.join("repo");
        fs::create_dir_all(&repo).unwrap();
        let t = T { tmp, repo };
        t.real(&["init", "-q", "-b", "main"]);
        fs::write(t.repo.join("a.txt"), "1\n").unwrap();
        t.real(&["add", "a.txt"]);
        t.real(&["commit", "-q", "-m", "init"]);
        t
    }
    pub fn root(&self) -> PathBuf {
        fs::canonicalize(self.tmp.path()).unwrap()
    }
    pub fn envs(&self, c: &mut Command) {
        let r = self.root();
        c.env("GIT_CONFIG_GLOBAL", r.join("gitconfig-global"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@e")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@e")
            .env("XDG_CONFIG_HOME", r.join("xdg"))
            .env("XDG_STATE_HOME", r.join("state"))
            .env("HOME", r.join("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", r.join("shim").display()),
            )
            .env_remove("AH_GIT_DEPTH")
            .env_remove("AH_GIT_REAL_GIT")
            .env_remove("AH_GIT_ORIG_HOOKS");
    }
    pub fn real(&self, args: &[&str]) -> Output {
        self.real_in(&self.repo, args)
    }
    pub fn real_in(&self, cwd: &Path, args: &[&str]) -> Output {
        let mut c = Command::new(REAL);
        self.envs(&mut c);
        let o = c.args(args).current_dir(cwd).output().unwrap();
        assert!(o.status.success(), "real git {args:?}: {}", s(&o));
        o
    }
    /// Run the real git directly (no wrapper), without asserting success.
    pub fn raw(&self, cwd: &Path, args: &[&str]) -> Output {
        let mut c = Command::new(REAL);
        self.envs(&mut c);
        c.args(args).current_dir(cwd).output().unwrap()
    }
    /// Like [`T::raw`] with extra environment variables.
    pub fn raw_env(&self, cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut c = Command::new(REAL);
        self.envs(&mut c);
        for (k, v) in env {
            c.env(k, v);
        }
        c.args(args).current_dir(cwd).output().unwrap()
    }
    /// ah-git's own CLI (`ah-git <args>`) in the repo.
    pub fn ah(&self, args: &[&str]) -> Output {
        self.ah_in(&self.repo, args, &[])
    }
    pub fn ah_in(&self, cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut c = Command::new(BIN);
        self.envs(&mut c);
        for (k, v) in env {
            c.env(k, v);
        }
        c.args(args).current_dir(cwd).output().unwrap()
    }
    /// `ah-git git <args>`
    pub fn gg(&self, args: &[&str]) -> Output {
        self.gg_in(&self.repo, args)
    }
    pub fn gg_in(&self, cwd: &Path, args: &[&str]) -> Output {
        let mut c = Command::new(BIN);
        self.envs(&mut c);
        c.arg("git").args(args).current_dir(cwd).output().unwrap()
    }
    /// `ah-git git <args>` with extra env vars.
    pub fn gg_env(&self, cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut c = Command::new(BIN);
        self.envs(&mut c);
        for (k, v) in env {
            c.env(k, v);
        }
        c.arg("git").args(args).current_dir(cwd).output().unwrap()
    }
    /// Run `ah-git git <args>` with a stub as the real git that logs every invocation, and return
    /// the output plus the logged invocations (the final exec of real git counts as one).
    pub fn counting(
        &self,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> (Output, Vec<String>) {
        let stub = self.root().join("stub-git.sh");
        let log = self.root().join("stub-git.log");
        fs::write(
            &stub,
            "#!/bin/sh\necho \"$*\" >> \"$AH_GIT_TEST_LOG\"\nexec /usr/bin/git \"$@\"\n",
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        let _ = fs::remove_file(&log);
        let mut all: Vec<(&str, String)> = vec![
            ("AH_GIT_REAL_GIT", stub.display().to_string()),
            ("AH_GIT_TEST_LOG", log.display().to_string()),
        ];
        for (k, v) in env {
            all.push((k, v.to_string()));
        }
        let pairs: Vec<(&str, &str)> = all.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let o = self.gg_env(cwd, args, &pairs);
        let lines = fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .map(|l| l.to_string())
            .collect();
        (o, lines)
    }
    /// through the `git` symlink
    pub fn shim(&self, args: &[&str]) -> Output {
        let mut c = Command::new(self.root().join("shim/git"));
        self.envs(&mut c);
        c.args(args).current_dir(&self.repo).output().unwrap()
    }
    pub fn hook_in(&self, base: &Path, rel: &str, body: &str) -> PathBuf {
        let p = base.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }
    /// Write a repo hook and trust the resulting tree.
    pub fn hook(&self, rel: &str, body: &str) -> PathBuf {
        let p = self.hook_raw(rel, body);
        self.trust();
        p
    }
    /// Write a repo hook without trusting it.
    pub fn hook_raw(&self, rel: &str, body: &str) -> PathBuf {
        self.hook_in(&self.repo.join(".ah-git"), rel, body)
    }
    pub fn trust_cmd(&self, args: &[&str]) -> Output {
        self.trust_in(&self.repo, args)
    }
    pub fn trust_in(&self, cwd: &Path, args: &[&str]) -> Output {
        let mut c = Command::new(BIN);
        self.envs(&mut c);
        c.arg("trust").args(args).current_dir(cwd).output().unwrap()
    }
    pub fn trust(&self) {
        let o = self.trust_cmd(&["--yes"]);
        assert!(o.status.success(), "{}", s(&o));
    }
    pub fn write(&self, rel: &str, content: &str) {
        let p = self.repo.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
        if rel.starts_with(".ah-git") {
            self.trust();
        }
    }
    /// Write a file without touching trust (even under .ah-git).
    pub fn write_untrusted(&self, rel: &str, content: &str) {
        let p = self.repo.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }
    pub fn commit_count(&self) -> usize {
        let o = self.real(&["rev-list", "--count", "HEAD"]);
        String::from_utf8_lossy(&o.stdout).trim().parse().unwrap()
    }
    pub fn log(&self, name: &str) -> String {
        fs::read_to_string(self.root().join(name)).unwrap_or_default()
    }
    pub fn p(&self, name: &str) -> String {
        self.root().join(name).display().to_string()
    }
}

pub fn marker(t: &T) -> bool {
    t.root().join("marker.txt").exists()
}
pub fn mark_hook(t: &T, body: &str) {
    t.hook_raw(
        "commit/10-mark",
        &format!("echo {body} >> {}", t.p("marker.txt")),
    );
}
