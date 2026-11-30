# Security policy

## Reporting a vulnerability

Please use the repository's private vulnerability reporting (the "Report a vulnerability" button
under the Security tab). Do not open a public issue for security problems.

## Threat model

`ah-git` exists so that checks a repository declares are not skipped by accident or by habit
(missing hook installation, `--no-verify`, a `core.hooksPath` override), and so that a freshly cloned
repository cannot run code on your machine just because you used `git` through `ah-git`.

What the trust gate protects against:

- Running a repo's `.ah-git/` scripts before you approved them, including after a `git pull` changed them. The approval is bound to a SHA-256 fingerprint of the whole tree (paths, executable bits, contents).
- Silent loosening of policy by a repo: an untrusted repo's `config.toml` is not read, and a global `allow_no_verify` setting wins over the repo's.
- Non-interactive callers (coding agents, CI) approving anything: they fail closed and need an explicit `ah-git trust --yes`.

The explicit skip (`git --ah-skip=<reason>`) is the intended escape hatch. It is bound to a one-shot token: a
random 128-bit id, stored in a 0600 file in the state dir that names the repository and expires in minutes, handed to
git only for that invocation and deleted afterwards, so setting `AH_GIT_SKIP_TOKEN` by hand (including against plain
git in machine-wide mode) does nothing. Every use is appended to `skip.log` and can be disabled with
`allow_skip = false`. The log is local and editable by the user, so it is an audit aid, not a tamper-proof record, and
anyone who can read your state dir while a skip is running could use that token for the rest of that one command.

What it does not protect against:

- A user who approves hooks without reading them.
- Scripts that a trusted hook calls (build files, test runners, other files in the repo): they are outside the fingerprint.
- Anyone who can already run code as you, write your trust store (`~/.local/state/ah-git/trust.toml`) or your global root.
- Machine-wide mode (`install-global`) extends enforcement to plain git but not to `--no-verify` or `-c core.hooksPath=...` typed against it, nor to repos with their own `core.hooksPath`.
- Bypassing `ah-git` altogether: calling `/usr/bin/git` directly, GUI or libgit2 clients, or removing `.ah-git/`. It is a guard rail for cooperative environments, not a sandbox. Server-side required checks remain the real backstop.

See [docs/trust.md](docs/trust.md) for details.
