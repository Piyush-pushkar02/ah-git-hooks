# Trust model

Hooks are code that runs when you type `git commit`. A freshly cloned repository must not get to run
its `.ah-git/` scripts just because you used `ah-git`, so repo hooks are gated by an explicit, per-repo approval.

## Fingerprint

`ah-git` computes a SHA-256 over the repo's `.ah-git/` tree: for every file, sorted by relative path, the
relative path, the executable bit and the content (symlinks: the target string plus the resolved content).
`config.toml` is included. Any addition, removal, edit or chmod changes it.

A repo is trusted iff the current fingerprint is recorded for it.

## Store

`$XDG_STATE_HOME/ah-git/trust.toml` (else `~/.local/state/ah-git/trust.toml`), keyed by the canonical
git common dir, so linked worktrees of one repo share an entry. Each trusted fingerprint has a timestamp.
Writes are atomic (temp file + rename); directories are 0700 and the file 0600. An unreadable or
malformed store counts as empty, i.e. nothing is trusted.

## Behaviour

When `.ah-git/` is new or changed:

- Repo hooks never run, and no repo dispatcher is injected. The repo's `config.toml` is not read.
- A command is *guarded* if its alias-resolved subcommand has a non-empty `.ah-git/<cmd>/` or
  `.ah-git/post-<cmd>/`, or the repo has any non-empty native-event folder (`commit/`, `push/`,
  `pre-commit/`, `commit-msg/`, ...) and the command is one of `commit`, `push`, `merge`, `pull`,
  `rebase`, `am`, `cherry-pick`, `revert`, `checkout`, `switch`, `gc`.
- Guarded and interactive (stdin and stderr are terminals): the hooks are listed and you are asked
  `Trust these hooks and continue? [y/N]`. `y` records the fingerprint and continues; anything else exits 1 without running git.
- Guarded and non-interactive (coding agents, CI): exit 1 with
  `ah-git: hooks in <root>/.ah-git are not trusted (new|changed). Review them and run: ah-git trust`. Git is not run.
- Everything else (`status`, `log`, `diff`, `fetch`, `clone`, ...) passes straight through. Hooks in your global root still apply.

There is no environment variable that skips the gate or the enforcement. The one deliberate way past it is
`git --ah-skip="reason" <command>`: it bypasses the gate for that single command, but only through a one-shot,
repo-bound token the wrapper creates itself and logs (`ah-git skips`), and it can be disabled with
`allow_skip = false` in the global or repo settings.

In machine-wide mode (`ah-git install-global`) plain git reaches `ah-git hook` directly. An untrusted `.ah-git/`
blocks the blocking events (`pre-commit`, `commit-msg`, `pre-push`, `pre-merge-commit`, `pre-rebase`,
`pre-applypatch`, `applypatch-msg`, `prepare-commit-msg`) with the same "not trusted" message and prints a
single warning line for the others, which then proceed without the repo's hooks.

## Commands

- `ah-git trust [--yes]`: list the hooks and record the fingerprint (asks on a terminal; `--yes` is required when non-interactive).
- `ah-git untrust`: remove this repo's entry.
- `ah-git doctor`: shows `trusted`, or `UNTRUSTED (new|changed)`, and the store path.

## What this does not protect against

- A trusted hook that itself runs other scripts in the repo (`make`, a test runner, `./scripts/x`) can be altered through those without changing the fingerprint. Keep hooks self-contained, or review what they call.
- Reviewing is on you: approving without reading approves whatever is there.
- Anyone who can write your trust store or your global root can already run code as you.
- Calling `/usr/bin/git` directly never involves `ah-git`; see [how-it-works](how-it-works.md#limits).
