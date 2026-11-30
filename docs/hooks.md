# Hooks

Hooks live in `<worktree root>/.ah-git/`, one folder per git subcommand. They are versioned with
the repository, so everyone who uses `ah-git` on it gets the same checks. A repo's hooks only run
once the user has [trusted](trust.md) them.

```
.ah-git/
  commit/10-lint          at git's pre-commit point
  push/10-tests           at git's pre-push point
  commit-msg/10-ticket    any standard githooks name runs at that native event
  tag/10-semver           any other subcommand: before git starts
  post-tag/10-notify      post-<cmd>: after git exited 0
  config.toml             optional settings
```

## Which files are hooks

Every executable regular file (or symlink to one) directly inside a folder is a hook.

- They run in **lexical filename order** (`10-foo` before `20-bar`; plain byte order, so `100-x` sorts before `20-x`).
- The first non-zero exit blocks the command and prints `ah-git: <folder> blocked by hook '<file>' (exit N)`. Later hooks do not run.
- Skipped: dotfiles and names ending in `.md`, `.txt`, `.sample`, `.disabled`. Sub-directories are ignored.
- Any other file that is not executable is probably a mistake, so the command **fails closed** with a message telling you to `chmod +x` it or rename it `.disabled`.

## When a folder runs

| Folder | Runs | Why |
|--------|------|-----|
| `commit/` | at git's native `pre-commit` | `git commit -a` and `git commit <path>` only update the index inside git, so a wrapper-side check beforehand would see a stale index |
| `push/` | at git's native `pre-push` | git computes the ref lines |
| a native hook name (`commit-msg/`, `pre-rebase/`, `post-checkout/`, `post-commit/`, ...) | at that native event | same args and stdin as git gives a hook |
| `<cmd>/` for any other git subcommand | before git starts (wrapper level) | for things with no native hook: `tag/`, `merge/`, `fetch/`, ... |
| `post-<cmd>/` (not a native name) | after git exited 0 | a failure is reported and makes `ah-git` exit non-zero |

`commit/` and `pre-commit/` both run at pre-commit (`commit/` first); likewise `push/` and `pre-push/`.
`merge/` is deliberately wrapper-level: the native `pre-merge-commit` would miss fast-forward merges.
The subcommand used for matching is the alias-resolved one (`git ci` with `alias.ci = commit` runs `commit/`).

If a hook was already present in the repo's original hooks directory (`.git/hooks`, or wherever the
user's `core.hooksPath` pointed), it still runs, after the folder hooks of that event.

## What a hook receives

- **Executed directly** (not through `sh -c`), so it needs a shebang line. Working directory is the worktree root.
- **Arguments**
  - native events: exactly what git passes (`commit-msg`: message file; `pre-push`: remote name and URL; ...).
  - wrapper-level folders: the user's arguments after the subcommand (`git tag -a v1 -m x` gives `-a v1 -m x`).
- **stdin**: for native events, git's stdin (e.g. pre-push ref lines `<local_ref> <local_sha> <remote_ref> <remote_sha>`), buffered once and fed to every hook in the event. Wrapper-level hooks inherit the terminal's stdin.
- **stdout / stderr** are inherited.
- **Environment**
  - `AH_GIT_SUBCOMMAND`: the folder being run (wrapper-level: the alias-resolved subcommand).
  - `AH_GIT_REPO_ROOT`: absolute worktree root.
  - `AH_GIT_HOOK_DIR`: the folder the hook lives in.
  - `AH_GIT_ARGS`: the user's original args after the subcommand, shell-quoted (set for native-event hooks, i.e. everything git itself runs).
  - `AH_GIT_DEPTH`: set for wrapper-level hooks only. While it is set, wrapper-level folders are skipped, so a hook that runs `git status` through the shim does not recurse. Native hooks, `--no-verify` refusal and hooksPath injection are unaffected.

## Skipping on purpose

`--no-verify` is refused, but there is one deliberate, logged way to skip: `git --ah-skip="hotfix, CI is red" commit ...`.
For that invocation `.ah-git/` and global-root hooks do not run and an untrusted repo does not block, while the
repo's original `.git/hooks` still do. The reason is mandatory (at least 3 characters), the option is stripped before
git sees it, and each use is logged to `skip.log` and listed by `ah-git skips`. See
[how-it-works](how-it-works.md#skipping-on-purpose---ah-skip) for the token mechanism.

## `git` inside hooks

Hooks are trusted code, so they should not pay the wrapper's cost (or recurse into it) for every `git`
they run. While a hook runs, `AH_GIT_REAL_GIT` is set to the real git and `PATH` starts with a private
directory (`$XDG_STATE_HOME/ah-git/real-bin/`, mode 0700) holding a `git` symlink to it. So `git` inside a
hook **is the real git**, not ah-git. Native hooks run under git's own configuration, so a `git commit`
made from a native hook still gets the injected `core.hooksPath` and runs the commit hooks. A wrapper-level
hook (`tag/`, `post-tag/`, ...) runs before that configuration exists, so a nested `git commit` there is plain
git: do not rely on enforcement from inside a wrapper-level hook. A user-set `AH_GIT_REAL_GIT` that points
at ah-git itself is ignored.

## Global hooks

`$XDG_CONFIG_HOME/ah-git/` (else `~/.config/ah-git/`) uses the same layout. It is your own directory,
so it is always trusted, and its hooks run before a repo's. If it exists, `ah-git` is active in every repo.

## Settings

`.ah-git/config.toml` (and the same file in the global root) accept only:

```toml
[settings]
allow_no_verify = false   # default; true permits --no-verify and `commit -n`
allow_skip = true         # default; false refuses `git --ah-skip=<reason> ...`
```

Unknown keys are errors and a malformed file fails closed. If both files set `allow_no_verify`, the global one wins, so a repo cannot loosen your own policy. `allow_skip` is off as soon as either file says `false` (the refusal names the file). An untrusted repo's settings are not read.

## Skipping hooks

`--no-verify` is refused for `commit`, `push`, `merge`, `am`, `rebase`, `cherry-pick`, `revert` and `pull`
(including abbreviations such as `--no-verif`), and so is `-n` for `commit` (including clusters such as `-an`).
For `push` and `merge`, `-n` means something else and is allowed. The same check is applied to non-shell
aliases after expansion. Set `allow_no_verify = true` to permit these.
