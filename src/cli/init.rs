//! `ah-git init`: scaffold `.ah-git/` with inert example hooks.

use crate::config;
use crate::realgit;
use std::path::PathBuf;

const EXAMPLE_COMMIT: &str = "#!/bin/sh
# Rename this file (drop `.sample`) and `chmod +x` it to activate.
# Runs at git's pre-commit point, so `git diff --cached` shows exactly what will be committed.
# Args: whatever git passes to pre-commit. Env: AH_GIT_REPO_ROOT, AH_GIT_ARGS, AH_GIT_HOOK_DIR.
# Exit non-zero to block the commit.
echo \"ah-git: example commit hook\" >&2
exit 0
";
const EXAMPLE_PUSH: &str = "#!/bin/sh
# Rename this file (drop `.sample`) and `chmod +x` it to activate.
# Runs at git's pre-push point. $1 = remote name, $2 = remote URL, and stdin carries lines of
#   <local_ref> <local_sha> <remote_ref> <remote_sha>
# Exit non-zero to block the push.
while read -r local_ref local_sha remote_ref remote_sha; do
  : \"checking $local_ref -> $remote_ref\"
done
exit 0
";
const README: &str = "# .ah-git

Hooks enforced by `ah-git` (a wrapper around git) for everyone who uses it on this repo.

Layout: one folder per git subcommand. Every executable file directly inside is a hook; they run
in lexical filename order (`10-foo`, `20-bar`) and the first non-zero exit blocks the command.

- `commit/`      runs at git's pre-commit point (the index is final), `push/` at pre-push
                 (remote name and URL as args, ref lines on stdin)
- `<native>/`    any standard githooks name (`commit-msg/`, `pre-rebase/`, ...) runs at that event
- `<cmd>/`       any other git subcommand (`tag/`, `merge/`, `fetch/`, ...) runs before git starts
- `post-<cmd>/`  runs after git exited successfully
- `config.toml`  optional: `[settings]` with `allow_no_verify = false`

Skipped: dotfiles and names ending in .md .txt .sample .disabled. Any other non-executable file
is an error (chmod +x it or rename it `.disabled`).
";

fn repo_root() -> Result<PathBuf, String> {
    let real = realgit::find();
    let ctx = realgit::discover(&real, &[]).ok_or("not inside a git repository")?;
    ctx.root.ok_or_else(|| "not inside a work tree".to_string())
}

pub fn init() -> i32 {
    let root = match repo_root() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("ah-git: {e}");
            return 1;
        }
    };
    let dir = config::repo_root_dir(&root);
    if dir.exists() {
        eprintln!("ah-git: {} already exists, not overwriting", dir.display());
        return 1;
    }
    let w = |p: PathBuf, c: &str| {
        std::fs::create_dir_all(p.parent().unwrap()).and_then(|_| std::fs::write(p, c))
    };
    let r = w(dir.join("commit/00-example.sample"), EXAMPLE_COMMIT)
        .and_then(|_| w(dir.join("push/00-example.sample"), EXAMPLE_PUSH))
        .and_then(|_| w(dir.join("README.md"), README));
    match r {
        Ok(()) => {
            println!("created {}", dir.display());
            println!("add your hooks there, then run `ah-git trust` once to approve them.");
            0
        }
        Err(e) => {
            eprintln!("ah-git: {e}");
            1
        }
    }
}
