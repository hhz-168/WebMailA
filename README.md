<div align="center">

<img src="assets/icon.svg" width="96" alt="WebMailA icon">

# WebMailA

**A fast, self-hosted mail client that stores every message as Markdown.**

[English](README.md) · [繁體中文](README.zh-TW.md) · [Website](https://hhz-168.github.io/WebMailA/)

![License: MIT](https://img.shields.io/badge/license-MIT-green)
![Rust](https://img.shields.io/badge/backend-Rust%20%2F%20Axum-orange)
![Svelte](https://img.shields.io/badge/frontend-Svelte%205-red)
![Platforms](https://img.shields.io/badge/runs-Docker%20%7C%20Windows%20%7C%20Linux-blue)

<img src="docs/assets/main-en.png" width="900" alt="WebMailA main window with demo mail">

<sub>Screenshots use built-in demo data — no real mailbox.</sub>

</div>

## Why WebMailA

Most webmail keeps your mail locked in a database or a cloud account. WebMailA syncs your IMAP mailbox into a plain folder of Markdown files you own: one `.md` file per message (YAML front matter + Markdown body), attachments as real files next to it. Grep it, back it up with Git, feed it to your own tools or AI — it is just files.

On top of that vault sits a modern three-pane client (Svelte 5 + Rust/Axum) that runs as a web app in Docker, or as a Windows/Linux desktop app (Tauri v2) with the same UI.

## Highlights

- **Markdown-native vault** — every message is a `.md` file; the original HTML is kept alongside for faithful display, Markdown is the search/AI data layer. Attachments are plain files.
- **Real IMAP sync** — multi-folder sync with folder tree, IMAP IDLE push (new mail in ~1s) plus a configurable polling fallback (30s–10min, default 2min), incremental UID sync, per-folder limits with older-mail backfill. Sync is pull-only: it never deletes or uploads server mail on its own.
- **Hotmail / Outlook.com OAuth2** — built-in authorization code + PKCE flow for Microsoft personal accounts (password login no longer works there). See [docs/microsoft-oauth.md](docs/microsoft-oauth.md). Presets for Gmail, Yahoo, iCloud, QQ, 163/126, 263 and more, with honest notes on app passwords / authorization codes.
- **Conversation or single-message view** — Gmail-style threaded conversations, or switch to one row per message.
- **Search that shows its work** — operators (`from:`, `subject:`, `tag:`, `is:unread`, `has:attachment`…), per-message match counts split by subject/sender/body, in-body highlighting with previous/next navigation in both HTML and Markdown views.
- **Tags that travel** — user-defined tags with colors, synced as IMAP keywords where the server supports them (local-only where it does not, e.g. Outlook).
- **Outlook-style reader** — compact header, attachment chips above the body, remote images blocked by default with per-sender trust, encrypted-PDF password preview, calendar invite cards with RSVP, SPF/DKIM/DMARC badges.
- **OnlyOffice editing (optional)** — open and edit Office attachments in the browser via a separate [onlyoffice-lite](https://github.com/hhz-168/onlyoffice-lite) service; edits write back to the vault file.
- **Fast at any size** — virtualized list/grid (only visible rows in the DOM), keyboard-first navigation, command palette, 8 themes + follow-system, comfortable/compact density, notification center.
- **12 UI languages** — 繁體中文、简体中文、English、日本語、한국어、ไทย、Tiếng Việt、Deutsch、Français、Español、Italiano、Bahasa Indonesia. Follows your browser language by default; switch instantly in Settings → Appearance & reading (saved on this device, synced across tabs). Dictionaries lazy-load per language, so the first load only carries the active one.
- **Semantic icon colors** — toolbar and sidebar icons are color-coded by meaning (reply purple, archive green, delete red, junk orange, star gold…) with matching palettes for light and dark themes, so actions are recognizable at a glance.

<img src="docs/assets/search-highlight-en.png" width="900" alt="Search match counts and in-body highlighting">

<img src="docs/assets/settings-themes-en.png" width="900" alt="Settings with themes and display options">

<img src="docs/assets/single-mode-en.png" width="900" alt="Single-message list mode">

## Quick start

### Docker (web)

```bash
docker build -t webmaila:local .
docker run --rm -p 127.0.0.1:8080:8080 -v webmaila-data:/data webmaila:local
```

Open <http://127.0.0.1:8080>. First launch seeds demo mail so you can explore before connecting an account. For Docker Compose with OnlyOffice, see `docker-compose.yml` and the notes in [README.zh-TW.md](README.zh-TW.md).

> ⚠️ The API has **no authentication** by design (single-user, local-first). Keep the port bound to `127.0.0.1`, or put it behind an authenticated reverse proxy. Never expose it directly to the internet.

### Local development

```bash
# Backend (http://127.0.0.1:8080)
cargo run -p webmail-server

# Frontend dev server (http://127.0.0.1:1420, proxies /api)
corepack pnpm --dir web dev
```

### Desktop (Tauri v2)

```bash
corepack pnpm --dir web tauri dev
```

## Connecting your mailbox

Open Settings → Account, pick a preset (or Custom), fill in your address and credentials, test the connection, then choose which folders to sync. For Hotmail/Outlook.com, follow the one-time Microsoft app registration in [docs/microsoft-oauth.md](docs/microsoft-oauth.md) and use “Sign in with Microsoft”.

Notes:

- Gmail/Yahoo/iCloud need an **app password**; QQ/163/126/263 need an **authorization code** with IMAP/SMTP enabled. The preset explains each case in the UI.
- Microsoft 365 **business** accounts are not supported yet (they require tenant OAuth2).
- Tokens/passwords stay in local `data/settings.json` (DPAPI-encrypted on Windows); the API never returns them.

## Data format

```
data/
└─ vault/
   ├─ mail/<folder>/<email-id>.md   # YAML front matter + Markdown body
   ├─ html/<email-id>.html          # original HTML sidecar (display layer)
   └─ attachments/<email-id>/...    # original attachment files
```

Back up the whole `data/` folder. Do not hand-edit the `.md` front matter; if `index.json` is ever corrupted, the app can rebuild it from the vault.

## Tests

```bash
cargo test -p webmail-core -p webmail-server
corepack pnpm --dir web test
corepack pnpm --dir web check
```

## License

[MIT](LICENSE) © HAO FU TECHNOLOGY CO., LTD.
