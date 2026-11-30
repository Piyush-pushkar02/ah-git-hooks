# How it works

## Modes

- **Wrapper mode**: the program was started as `git` (a symlink, see `ah-git install-shim`), or as `ah-git git <args>` / `ah-git -- <args>`.
- **Own CLI**: started as `ah-git`: `init`, `doctor`, `trust`, `untrust`, `install-shim`, `uninstall-shim`, and the internal `hook`.

## Wrapper flow

Every real-git subprocess costs real time (on macOS `/usr/bin/git` is the `xcrun` stub), so the wrapper
decides as much as it can from the file system and only then asks git anything.

1. Find real git (below): a `PATH` scan, no subprocess. Skip git's global options (`-C`, `-c`, `--git-dir`, `--work-tree`, `--namespace`, `--super-prefix`, `--config-env`, `--attr-source`, and `=` forms) to find the subcommand. No subcommand, or `clone`/`init`/`help`/`version`: exec git untouched.
2. **Zero-subprocess passthrough.** Start from the cwd (moved by each `-C <path>` in order) and walk up looking for a `.ah-git/` directory, stopping at the first directory that has a `.git` entry (directory or file, so plain repos, linked worktrees and submodules are all boundaries) or at the filesystem root. Nothing found and no global root: exec git with the untouched args, having spawned nothing. The walk is not trusted, and the slower `rev-parse` path (step 4) is used instead, when `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_CEILING_DIRECTORIES`, `--git-dir` or `--work-tree` is in play.
3. **Read-only builtins skip everything.** For `status`, `log`, `diff`, `show`, `rev-parse`, `rev-list`, `ls-files`, `ls-tree`, `cat-file`, `blame`, `describe`, `grep`, `shortlog`, `merge-base`, `for-each-ref`, `show-ref`, `name-rev`, `diff-index`, `diff-tree`, `diff-files`, `check-ignore`, `check-attr`, `var`, `version`, `help`, `config` and `ls-remote`, git is exec'd directly (no trust hash, no dispatcher, no injection), unless the repo or the global root has a `<cmd>/` or `post-<cmd>/` folder for that command, or a `post-index-change/`, `fsmonitor-watchman/` or `reference-transaction/` folder; then the full path below is taken. This works even in an untrusted repo, since nothing of the repo is executed. Unknown subcommands (possible aliases) always take the full path.
4. Full path: one `git rev-parse` (honouring the user's `-C`, `--git-dir`, `--work-tree`) yields the work tree, git dir, common dir and hooks path together. Not in a work tree, or a bare repo: exec git untouched. A second query (`config core.hooksPath`) is only made when the hooks path is not the default.
5. Resolve aliases: only for a subcommand that is not a known builtin, read `alias.<name>` through real git. Non-shell aliases are split shell-style and expanded, up to 5 levels; shell aliases (`!...`) are left alone, and re-enter the shim if they call `git`.
6. The repo's `.ah-git/` is only looked at (and its [trust](trust.md) fingerprint only computed, once) if something in it can apply to this command: its own `<cmd>/` or `post-<cmd>/` folder, any native-event folder, or a `config.toml`.
7. Refuse hook-skipping flags (see [hooks](hooks.md#skipping-hooks)) unless `allow_no_verify = true`.
8. Run wrapper-level `<cmd>/` hooks (not `commit`/`push`, which run natively), unless `AH_GIT_DEPTH` is set.
9. Generate the dispatcher and exec real git with `-c core.hooksPath=<dispatcher dir>` inserted right before the subcommand. Command-line `-c` overrides the user's own `-c core.hooksPath=...` and `GIT_CONFIG_COUNT` config. With `post-<cmd>/` hooks the process is spawned, waited on, and the exit code propagated (128+signal on signal death); otherwise it is replaced by `exec`.

No environment variable can switch off the trust gate, the `--no-verify` refusal or the hooksPath injection; the variables that influence the fast paths (`GIT_DIR` and friends) only ever send the wrapper to the slower, fully checking path.

### Known gap in the fast path

The walk assumes the work tree is where `.git` is. A repository that places its work tree elsewhere with
`core.worktree` (or a bare-looking git dir with a configured work tree) can have its `.ah-git/` missed by
the walk, and is then treated as a plain git command. Set `GIT_DIR`/`GIT_WORK_TREE` or use `--git-dir`/`--work-tree` for such
repositories to force the `rev-parse` path, or avoid `core.worktree`.

## Dispatcher

For every native event that has hooks (and every executable, non-`.sample` hook in the original hooks directory),
`<git-common-dir>/ah-git/hooks/<name>` is made a symlink to the ah-git binary (replaced only if it is not already
one pointing there; an old script-form dispatcher is replaced too, via a temp symlink and a rename). When git
fires the event it runs that symlink; the binary sees its argv[0] is the hook name, checks natively whether anything
applies, and otherwise re-checks trust, runs the folders for that event (`commit/` then `pre-commit/` for
pre-commit, ...) with the buffered stdin, and then chains the original hook of the same name. The original hooks
directory is whatever `core.hooksPath` pointed at before (else `<git-common-dir>/hooks`); it is handed over in
`AH_GIT_ORIG_HOOKS`.

Because git itself runs these hooks, they see the real index (`git commit -a`, `git commit <path>`) and
git's own pre-push ref lines. The binary must not itself be named `git`.

## Real-git discovery

`AH_GIT_REAL_GIT` if set and not ah-git itself (used exactly as given); else the first executable `git` on
`PATH` that is not the running binary (compared by device and inode); else `/usr/bin/git`. This is plain
file system work, no subprocess. All internal queries use that binary, so the wrapper never recurses into
itself. Hooks get the same binary as `git` (see [hooks](hooks.md#git-inside-hooks)).

### macOS: skipping the `xcrun` stub

On macOS `/usr/bin/git` is a stub that finds the toolchain git through `xcrun` and execs it, which roughly
doubles the cost of every git process start (about 37 ms against 16 ms on a typical machine). When the
result above was not given explicitly and is `/usr/bin/git`, ah-git resolves the developer directory without
a subprocess (`$DEVELOPER_DIR` if non-empty, else the target of `/var/db/xcode_select_link`, else
`/Library/Developer/CommandLineTools`) and uses `<devdir>/usr/bin/git` if it is an executable file and not
ah-git itself; otherwise it keeps the stub. `ah-git doctor` shows `real git: <path> (via /usr/bin/git stub -> toolchain)`.

The stub and the toolchain git are the same binary with the same exec path, version, system config and
credential helper configuration. The one difference observed: the stub exports `SDKROOT`, `CPATH`,
`LIBRARY_PATH` and `MANPATH` into git's environment (and therefore into hooks and aliases), the direct path
does not. A hook that depends on those variables being set by git should set them itself. To force the stub,
set `AH_GIT_REAL_GIT=/usr/bin/git`.

## Machine-wide mode (`ah-git install-global`)

The wrapper only sees git invocations that go through it. For plain `/usr/bin/git`, the toolchain git, IDEs
and other tools that shell out to git, `ah-git install-global` sets git's **global** `core.hooksPath` to
`<state dir>/ah-git/global-hooks/`. That directory holds **symlinks to the ah-git binary**, one per hook name
(`pre-commit -> /path/to/ah-git`, ...). When git runs such a hook, the binary sees its own argv[0] is a hook name
and runs in hook mode for that event (the same as `ah-git hook <name> "$@"`, which keeps working). If a different
global `core.hooksPath` was set, its value is saved in `global-mode.toml` and that directory is chained after
ah-git's hooks; `ah-git uninstall-global` restores it (or unsets the key) and removes the directory. The config
write uses real git and honours `GIT_CONFIG_GLOBAL`. The per-repo dispatcher directory the wrapper injects
(`<git-common-dir>/ah-git/hooks/`) uses the same symlinks; old script-form dispatchers are replaced by symlinks
the next time `install-global` or the wrapper writes them.

**Hot hooks are opt-in.** Each hook invocation is a process start, and some hooks fire constantly
(`reference-transaction` several times per ref update, `post-index-change`). By default `install-global` does
not create dispatchers for `reference-transaction`, `post-index-change`, `fsmonitor-watchman`, the `p4-*` hooks
and `sendemail-validate`; `install-global --all-hooks` creates every client-side name. It prints the names it left
out. The consequence: with the default set, a repo's own `.git/hooks/<one of those>` or an `.ah-git/<one of
those>/` folder does not run through plain git. `ah-git doctor` warns when the current repo needs such a name.
Through the shim nothing is lost: the wrapper's per-repo dispatcher directory covers the events in use plus
every existing original hook.

**The check comes first and is native.** Before any git subprocess, config parsing or hashing, the hook process
checks in-process whether anything could apply: no `.ah-git/<folder>` for this event in the work tree (`commit/`
and `pre-commit/` both mean pre-commit, `push/` and `pre-push/` pre-push), none in the global root, and no
executable original hook of that name (in `<git dir>/hooks`, the directory the wrapper saw, or the saved previous
global directory, which is read from the small state file only if it exists). If so it exits 0. It uses what git
gives hooks: cwd is the work tree root, and `GIT_DIR` when set. When it cannot be sure (a linked worktree or
submodule, where `.git` is a file, or no usable git dir) it takes the full path. The full path also avoids the
`rev-parse` subprocess in the common case: a `.git` directory in the cwd (with no `GIT_DIR`, `GIT_WORK_TREE` or
`GIT_COMMON_DIR` in the environment) already identifies the repository, so nothing the caller could put in the
environment can point a hook at another repo's hooks or make it skip them.

`ah-git hook <name>` behaves the same whichever way it is reached: trust gate, `.ah-git/` folders, global-root
folders, then the originals (`<git-common-dir>/hooks/<name>` or the directory the wrapper saw, and the saved
previous global directory). It never chains into one of ah-git's own dispatchers: a candidate that resolves
(symlinks followed) to the running binary by device and inode, or an old script carrying the `generated by ah-git`
marker, or any directory that is the global or a repo dispatcher directory, is skipped, so the wrapper reading
`core.hooksPath` and finding the global ah-git directory cannot recurse. When the wrapper is used as well, its
injected per-repo `-c core.hooksPath` wins (a single value), so every hook runs exactly once.

With an untrusted `.ah-git/` reached through plain git, blocking events (`pre-commit`, `commit-msg`, `pre-push`,
`pre-merge-commit`, `pre-rebase`, `pre-applypatch`, `applypatch-msg`, `prepare-commit-msg`) fail closed with
the "not trusted ... run: ah-git trust" message; the other events print one warning line and exit 0.

**Cost.** A hook process is one start of the ah-git binary, about 12 to 15 ms on a typical Mac when there is
nothing to do. Measured on one machine (median of 30 commits, plain toolchain git): a commit in a repo with
nothing to do takes about 39 ms with machine-wide mode off, about 100 ms with the default set (four hooks run
for a commit) and about 176 ms with `--all-hooks`. What remains is the process starts themselves. Using the
shim has no such per-hook cost for repos without hooks.

`ah-git doctor` calls the dispatchers stale if a symlink's target is missing or is not this binary (re-run
`install-global`; reinstalling the binary to the same path keeps them valid).

### What machine-wide mode does not cover

- `--no-verify` and `-c core.hooksPath=...` typed against real git (only the wrapper can refuse those).
- Repositories that set their own `core.hooksPath` (husky-style): a local value overrides the global one, and
  ah-git cannot see those invocations. `ah-git doctor` reports such an override.
- Clients that do not run git hooks at all (libgit2-based tools, many GUIs).
- Other machines: it is a per-user setting.

## Skipping on purpose (`--ah-skip`)

`git --ah-skip="reason" <command>` (wrapper only; only the `=` form is accepted, a bare `--ah-skip` is refused) is the one deliberate bypass. The
option is stripped before real git sees it. For that one invocation the `.ah-git/` and global-root hooks (native
and wrapper-level, pre and post) do not run and the trust gate does not block; hooks from the repo's original
`.git/hooks` still run. `--no-verify` stays refused. It cannot be forged with an environment variable, because in
machine-wide mode plain git also reaches `ah-git hook`: the wrapper creates a random one-shot token file (128 bits
from `/dev/urandom`, mode 0600, holding the pid, the repo's git common dir and an expiry five minutes out) in the
state dir, passes only its id to git in `AH_GIT_SKIP_TOKEN`, runs git as a child, and deletes the file afterwards
(expired files are garbage-collected). `ah-git hook` honours a skip only if that file exists, has not expired and
names this repository. Each skip appends a tab-separated line (time, repo, command, reason, user) to
`<state dir>/ah-git/skip.log` (0600) and prints `ah-git: hooks skipped for 'git <cmd>' (reason: ...); logged to
<path>`; if the log or token cannot be written the skip is refused. `ah-git skips [--repo] [-n N]` lists recent
entries. With no `.ah-git/` and no global root the option is just stripped (nothing is skipped, nothing is logged).

## Limits

- Anyone calling real git directly (`/usr/bin/git`), a GUI or libgit2-based client, or an IDE that does not use your `PATH`, bypasses it.
- Editing or deleting `.ah-git/` changes what is enforced; an edit needs a new trust approval, but a deletion simply removes the checks.
- A repo with no `.ah-git/` and no global root is plain git.
- Server-side required checks (CI, branch protection) remain the real backstop.
- Unix only.
