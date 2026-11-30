# Contributing

Thanks for helping. This is a small Unix-only Rust binary crate (Rust 1.85+).

## Build, test, lint

```sh
cargo build --release
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI runs the same three checks on Linux and macOS. The tests need a real `git` at `/usr/bin/git`.

## Layout

- `src/args.rs` git argument parsing, skip-flag detection, alias expansion
- `src/config.rs` hook folders and the settings file
- `src/hooks.rs` running hooks, dispatcher generation, `ah-git hook`
- `src/wrapper.rs` wrapper flow
- `src/trust.rs` fingerprint and trust store
- `src/cli/` the `ah-git` subcommands
- `tests/` integration tests (one file per area, helpers in `tests/common/mod.rs`)
- `docs/`, `examples/hooks/`

## Adding a test

Integration tests build a throwaway repo and drive the real binary. Use the helper in `tests/common`:

```rust
mod common;
use common::*;

#[test]
fn my_case() {
    let t = T::new();                       // temp repo with one commit; user git config is isolated
    t.hook("commit/10-fail", "exit 1");     // writes the hook and trusts the tree
    t.write_untrusted("a.txt", "2\n");
    let o = t.gg(&["commit", "-a", "-m", "x"]);   // `ah-git git commit ...`; t.shim(..) uses a `git` symlink
    assert_eq!(o.status.code(), Some(1), "{}", s(&o));
}
```

Use `hook_raw` / `write_untrusted` when the test is about trust. Unit tests for pure logic live next to the code.

## Guidelines

- Keep dependencies small; no async runtime.
- Enforcement must fail closed: no environment variable may disable the trust gate or the `--no-verify` refusal.
- Update `docs/` and `CHANGELOG.md` for user-visible changes.
- Please do not report security problems in public issues, see `SECURITY.md`.
