# Cliparcel

## Development Rules

- Use a worktree if you need to create a branch. Save the worktree branch to ./.worktrees. Ask user before using worktrees. Never use `git switch`.
- Follow /caveman-commit skill for commit messages.
- Before completing a Rust task, run `cargo fmt --all` and `cargo clippy --all-targets --all-features -- -D warnings`. No warnings should be emitted.
- For agents: do NOT change or create `README.md`.

## Agent skills

### Issue tracker

Track issues and specs in GitHub Issues for `WodenJay/Cliparcel`. See `docs/agents/issue-tracker.md`.

### Triage labels

Use the five default triage labels. See `docs/agents/triage-labels.md`.

### Domain docs

Cliparcel uses a single context: `GLOSSARY.md` at the root and ADRs in `docs/adr/`. See `docs/agents/domain.md`.