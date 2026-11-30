# Issue tracker: GitHub

Issues and specs live in [WodenJay/Cliparcel Issues](https://github.com/WodenJay/Cliparcel/issues). Use the `gh` CLI in PowerShell from this checkout, or pass `--repo WodenJay/Cliparcel` explicitly.

- **Publish a ticket or spec:** `gh issue create --title '...' --body-file $BodyPath`. For multiline Markdown, write the body to a temporary file first.
- **Fetch a ticket:** `gh issue view <number> --json number,title,body,state,labels,assignees,comments,url`.
- **Find work:** `gh issue list --state open --label <label>`.
- **Triage:** use `gh issue edit <number> --add-label <label>` or `--remove-label <label>`. See `triage-labels.md` for role names.
- **Comment or close:** `gh issue comment <number> --body '...'` or `gh issue close <number> --comment '...'`.
- **Link tickets:** use `--parent <number>` for sub-issues and `--blocked-by <number>` for dependencies when creating a ticket.

## Pull requests as a triage surface

**PRs as a request surface: no.**

## Wayfinding

For `/wayfinder`, keep the map in one issue labelled `wayfinder:map`. Link tickets as sub-issues, label each `wayfinder:<type>` (`research`, `prototype`, `grilling`, or `task`), and record blockers as issue dependencies. Pick the first open, unassigned child in map order with no open blockers. Claim it with `gh issue edit <number> --add-assignee @me`. When resolved, comment with the result, close the child, and add a summary and link to the map.
