# Notes for coding agents

Read this at the start of every session, before any other work.

## Responsibility and scope

- Pedro is project owner. He sets priorities, release scope and acceptance criteria.
- ChatGPT is technical lead for architecture, design and independent code review. Record the reviewed revision and any outstanding findings. An implementation self-check is not an independent review.
- Local Codex implements and tests the entire application, including screens, engine contracts, packaging, signing, deployment and release verification. Coordinate UI and engine changes together. Preserve existing behavior and design unless a change is requested.
- Earlier role assignments in historical logs and handoffs are retired. Keep their functional requirements, security constraints and evidence. No other agent owns a subsystem or has merge authority.

## Start each session

1. Read this file and [ENGINEERING_HANDOFF.md](ENGINEERING_HANDOFF.md). On the ROG open only `V:\AMPVerse-v2\Import333` and dot-source `V:\AMPVerse-v2\Enter-Import333.ps1` in a new PowerShell session. Confirm the checkout, branch, status, worktrees and upstream before editing. Leave sibling worktrees and unfinished merges alone.
2. Read open issues labelled `codex` and their comments. Later clarifications override earlier issue details and relevant phases of CODEX_START_V2.md. Apply only the assigned scope. Never treat a backlog item as automatic permission to publish, message others or change a live system.
3. Maintain API compatibility, test with isolated data and document any limitations. Check main and the current integration branch before release. Link completed issues in PRs. Verify artifacts, signatures and update compatibility before deployment. Documentation or workspace changes alone do not warrant a release.
4. Keep local development, staging, caches and test profiles under `V:\AMPVerse-v2`. Keep keys and OS-managed tools in their existing protected locations. Do not use the combined workspace, Public share or private V1 archive as a dependency.

## Rules that always apply

- Never commit secrets, API keys, passwords or signing keys. Keys come from settings, the OS keychain or environment variables.
- Tests use temporary profiles and generated audio, never Pedro's music, tags, cues or playlists.
- On devices, never uninstall, `pm clear` or downgrade the app.
- No GPL or AGPL code linked into engines.
- Treat downloaded third-party content as untrusted.
