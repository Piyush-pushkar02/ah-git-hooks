# ah-git-hooks

`ah-git` is a transparent wrapper around the real `git` that enforces hooks declared in the
repository itself, so they cannot be skipped by "the hooks aren't installed in this clone",
`--no-verify`, or `-c core.hooksPath=...`.

- Hooks are plain executables in `.ah-git/<git-command>/`, versioned with the repo.
- They run at the right moment: `commit/` at git's pre-commit point (the index is final, even for `git commit -a`), `push/` at pre-push (with git's ref lines), anything else before the command.
- A repo's hooks only run after you approve them with `ah-git trust`, so cloning a repo never runs its scripts behind your back.

## Quickstart

```sh
cargo install --path .                # or: cargo build --release
ah-git install-shim                   # symlinks ~/.local/bin/git -> ah-git; follow the PATH hint it prints

cd your-repo
ah-git init                           # creates .ah-git/commit and .ah-git/push with inert samples
cp path/to/examples/hooks/commit/10-no-debug-statements .ah-git/commit/
ah-git trust                          # review and approve
git commit -a -m "feat: x"            # the hook runs; --no-verify is refused
ah-git doctor                         # what is enforced here
```

Without the shim, run `ah-git git commit ...`. To cover plain `git` too (IDEs, other tools), `ah-git install-global`
points git's global `core.hooksPath` at ah-git (undo with `ah-git uninstall-global`). When a hook really must be bypassed,
`git --ah-skip="reason" commit ...` does so on the record (`ah-git skips` lists them); `--no-verify` stays refused.

## Install

Build from source (Rust 1.85 or newer, Unix only):

```sh
cargo build --release     # target/release/ah-git
```

`ah-git install-shim [--dir DIR]` creates a `git` symlink (default `~/.local/bin`); the directory must come
first in `PATH`. `ah-git uninstall-shim` removes it. Nothing else is installed or modified.

## Documentation

- [docs/hooks.md](docs/hooks.md): folder layout, ordering, skip rules, timing, what hooks receive
- [docs/trust.md](docs/trust.md): the per-repo trust gate
- [docs/how-it-works.md](docs/how-it-works.md): dispatcher, hooksPath injection, real-git discovery, aliases
- [examples/hooks/](examples/hooks/): ready-to-copy example hooks
- [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), [CHANGELOG.md](CHANGELOG.md)

## Limits

On macOS the wrapper execs the toolchain git directly instead of the `/usr/bin/git` xcrun stub (faster; git then does not get the `SDKROOT`/`CPATH`/`LIBRARY_PATH`/`MANPATH` variables the stub sets). Set `AH_GIT_REAL_GIT=/usr/bin/git` to force the stub.

Anyone calling `/usr/bin/git` directly (unless machine-wide mode is on, which still does not stop `--no-verify`, `-c core.hooksPath=...` or a repo's own `core.hooksPath`), a GUI or libgit2 client, or editing or deleting `.ah-git/` still
bypasses it. Server-side required checks remain the real backstop. A trusted hook that runs other scripts
in the repo is not covered by the trust fingerprint. See [docs/how-it-works.md](docs/how-it-works.md#limits).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
