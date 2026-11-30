# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed
- Much lower per-call overhead: a repo without `.ah-git/` (and no global root) is detected from the file system and git is exec'd with no subprocess spawned first; read-only builtins (`status`, `log`, `diff`, `rev-parse`, ...) skip hashing, dispatcher generation and injection when no hook folder applies, even in untrusted repos; the full path now needs one `rev-parse` instead of two or three; aliases are only looked up for non-builtin names; the trust fingerprint is computed only when something in `.ah-git/` applies to the command.
- Hooks now run with `AH_GIT_REAL_GIT` set and a private `real-bin/git` symlink first on `PATH`, so `git` inside a hook is the real git.
- A user-set `AH_GIT_REAL_GIT` that resolves to ah-git itself is ignored.
- Real-git discovery compares candidates by device and inode instead of canonicalising each one.
- Read-only commands in a repo with a broken `config.toml` run silently instead of with a warning (no config is read for them).

### Added
- macOS: real-git discovery skips the `/usr/bin/git` xcrun stub and execs the toolchain git directly (developer dir from `$DEVELOPER_DIR`, the xcode-select link, or the Command Line Tools default; no subprocess). An explicit `AH_GIT_REAL_GIT` is always used as given. `ah-git doctor` reports `(via /usr/bin/git stub -> toolchain)`.
- Tests for the fast paths, `-C`, `GIT_DIR`/`--git-dir`, nested repo boundaries, worktrees and `.git` files, and the real git seen by hooks.
- Documented the known `core.worktree` gap of the fast path.

## [0.1.0]

### Added
- `ah-git` wrapper that execs the real `git` (found via `AH_GIT_REAL_GIT`, `PATH`, or `/usr/bin/git`), usable as a `git` symlink shim or as `ah-git git <args>`.
- Folder-based hooks in `.ah-git/<git-command>/`: executable files run in lexical order, first non-zero exit blocks; dotfiles and `.md` `.txt` `.sample` `.disabled` files are skipped; non-executable files fail closed.
- `commit/` and `push/` run at git's native pre-commit and pre-push points through a generated dispatcher (`-c core.hooksPath`), so they see the final index and git's ref lines; native-named folders (`commit-msg/`, `pre-rebase/`, ...) run at their native event.
- Wrapper-level `<cmd>/` hooks before any other subcommand and `post-<cmd>/` hooks after a successful run, with a recursion guard.
- Chaining of hooks already present in the original hooks directory.
- Refusal of `--no-verify` (and abbreviations) for commit, push, merge, am, rebase, cherry-pick, revert and pull, and of `-n` for commit, including through non-shell aliases; `allow_no_verify` setting to opt out.
- Global hook root in `$XDG_CONFIG_HOME/ah-git/`, running before repo hooks.
- Per-repo trust gate based on a SHA-256 fingerprint of `.ah-git/`, with `ah-git trust` and `ah-git untrust`; untrusted guarded commands prompt on a TTY and fail closed otherwise.
- `ah-git init`, `ah-git doctor`, `ah-git install-shim`, `ah-git uninstall-shim`.
- Fail-closed handling of malformed settings files.
- Example hooks, documentation, and an integration test suite.

[Unreleased]: #unreleased
[0.1.0]: #010
