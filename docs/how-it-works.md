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

For every native event that has hooks (and every executable, non-`.sample` hook in the original hooks directory), `<git-common-dir>/ah-git/hooks/<name>` is written:

```sh
#!/bin/sh
exec '<absolute path of the ah-git binary>' hook <name> "$@"
```

Files are rewritten only when their content differs, written to a temp file and renamed, mode 755.
When git fires the event it runs `ah-git hook <name>`, which re-checks trust, runs the folders for that
event (`commit/` then `pre-commit/` for pre-commit, ...) with the buffered stdin, and then chains the
original hook of the same name. The original hooks directory is whatever `core.hooksPath` pointed at before
(else `<git-common-dir>/hooks`); it is handed over in `AH_GIT_ORIG_HOOKS`.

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

## Limits

- Anyone calling real git directly (`/usr/bin/git`), a GUI or libgit2-based client, or an IDE that does not use your `PATH`, bypasses it.
- Editing or deleting `.ah-git/` changes what is enforced; an edit needs a new trust approval, but a deletion simply removes the checks.
- A repo with no `.ah-git/` and no global root is plain git.
- Server-side required checks (CI, branch protection) remain the real backstop.
- Unix only.
