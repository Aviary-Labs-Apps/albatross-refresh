# Albatross Feedback Relay (Cloudflare Worker)

Receives bug reports, feature requests, and general feedback from the Albatross Refresh Control settings window and creates public GitHub issues in `Aviary-Labs-Apps/albatross-refresh` without shipping a GitHub token inside the desktop app.

## Endpoints

- `GET /` or `GET /health` — Health check returning `{ "ok": true, "service": "albatross-feedback-relay" }`.
- `POST /` or `POST /issues` — Validates JSON payload and creates a GitHub issue.

### Request JSON

```json
{
  "kind": "bug",
  "title": "Refresh rate stays at 60 Hz after plugging in",
  "description": "Steps to reproduce and expected behavior...",
  "app_version": "0.1.0",
  "os": "windows (x86_64)",
  "diagnostics": "optional multi-line string"
}
```

- `kind`: `"bug"` (label `bug`), `"feature"` (label `enhancement`), or `"feedback"` (label `feedback`).
- `title`: 3–120 characters (newlines stripped).
- `description`: 10–6000 characters.
- `diagnostics`: optional, up to 4000 characters.

### Response JSON (`201 Created`)

```json
{
  "url": "https://github.com/Aviary-Labs-Apps/albatross-refresh/issues/42",
  "number": 42
}
```

## Deploy

From this directory (`workers/feedback-relay`):

```bash
npx wrangler@latest login
npx wrangler@latest secret put GITHUB_TOKEN
npx wrangler@latest deploy
```

Set `GITHUB_TOKEN` to a fine-grained GitHub PAT owned by `Aviary-Labs-Apps`, scoped to **only** `albatross-refresh`, with **Issues: Read and write** (and auto-included **Metadata: Read-only**).

Never commit secrets to `wrangler.toml` or source control.
