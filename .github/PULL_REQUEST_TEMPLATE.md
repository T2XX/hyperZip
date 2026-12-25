## What does this PR do?

<!-- One or two sentences. Link the issue it closes, e.g. "Closes #12". -->

## Type of change

- [ ] `feat` — new feature
- [ ] `fix` — bug fix
- [ ] `perf` — performance improvement
- [ ] `refactor` — no external behavior change
- [ ] `docs` — documentation only
- [ ] `test` — tests only
- [ ] `chore` — build config, dependencies, or chores
- [ ] `translate` — localization

## Affected area

- [ ] `hyperzip-core` (formats, security, hashing, recovery)
- [ ] `hyperzip-win` (native Windows layer)
- [ ] `hyperzip-gui` (desktop app)
- [ ] `hyperzip-cli` (`hzip`)
- [ ] `hyperzip-shell` (Explorer integration)
- [ ] Documentation (`README`, `docs/`)

## Checklist

- [ ] `cargo test --workspace` passes locally
- [ ] New or changed parsers / security rules have tests in `crates/hyperzip-core/tests/`
- [ ] No new compiler warnings or leftover debug files
- [ ] Documentation updated in **both** `docs/en-us/` and `docs/zh-cn/` when behavior changed
- [ ] CLI flags, defaults, or config keys are reflected in `user-guide/cli-guide.md` (both languages)
- [ ] Release workflow or packaging changes are reflected in `developer-guide/building-and-release.md`

## Notes for reviewers

<!-- Screenshots, benchmark numbers, trade-offs, or anything that needs a closer look. -->
