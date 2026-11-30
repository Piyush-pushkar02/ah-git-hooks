# Example hooks

Generic hooks laid out exactly as they would sit in a repository. To try one, copy the folder into
the repo as `.ah-git/` and approve it:

```sh
mkdir -p .ah-git
cp -R path/to/examples/hooks/commit .ah-git/        # or push, commit-msg, tag
ah-git trust
```

| File | Runs | What it does |
|------|------|--------------|
| `commit/10-no-debug-statements` | at pre-commit | rejects staged additions containing `console.log(`, `debugger`, `pdb.set_trace(`, ... |
| `commit-msg/10-conventional-commit` | at commit-msg | requires `type(scope): description` subjects |
| `push/10-run-tests` | at pre-push | runs the project's test command (`PUSH_TEST_COMMAND` to override) |
| `tag/10-semver-tag` | before `git tag` | only allows `vMAJOR.MINOR.PATCH[-pre][+build]` tag names |

All are POSIX `sh`, must stay executable (`chmod +x`), and exit non-zero to block. See
[docs/hooks.md](../../docs/hooks.md) for what each hook receives.
