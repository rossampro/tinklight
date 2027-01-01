<p align="center">
  <img src="crates/tinklight/assets/icon.png" alt="Tinklight logo" width="96" height="96" />
</p>

<h1 align="center">Tinklight</h1>

<p align="center">
  Fast native Rust desktop client for Hermes Agent on Windows 11 and Linux/Arch.<br />
  Built with <code>gpui-ce 0.3.0</code>, <code>tokio</code>, and Portal design tokens.
</p>

<p align="center">
  <a href="https://github.com/rossampro/tinklight/actions/workflows/ci.yml">
    <img src="https://github.com/rossampro/tinklight/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI" />
  </a>
  <a href="https://github.com/rossampro/tinklight/releases">
    <img src="https://img.shields.io/github/v/release/rossampro/tinklight?include_prereleases&label=release" alt="Release" />
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/github/license/rossampro/tinklight" alt="MIT License" />
  </a>
</p>

Unofficial client — not affiliated with Nous Research. Standalone Rust workspace with vendored `schemas/` and embedded SIL OFL 1.1 fonts.

## Download & Install

- **Windows Installer (latest `main`)**: [Tinklight-Setup-x86_64.exe](https://github.com/rossampro/tinklight/releases/download/latest/Tinklight-Setup-x86_64.exe)
  - Per-user install to `%LOCALAPPDATA%\Programs\Tinklight` (no admin prompt required).
  - Auto-closes a running Tinklight instance during upgrades, creates Start Menu (and optional Desktop) shortcuts, and registers in **Add or Remove Programs**.
  - Preserves your configuration and connection settings in `%LOCALAPPDATA%\Tinklight`.
  - *Note:* Unsigned installers may show a one-time Windows SmartScreen prompt (**More info → Run anyway**).
- **Windows Portable & Linux Releases**: [github.com/rossampro/tinklight/releases](https://github.com/rossampro/tinklight/releases)
  - `tinklight-windows-x86_64.zip` (includes `scripts/install-win.ps1`)
  - `tinklight-linux-x86_64.tar.gz` (includes `tinklight.desktop`)
  - `SHA256SUMS.txt` checksums for all assets

## Features

- **Portal Shell & Personalization**: Custom titlebar with scrollable tabs and middle-click close, floating tab and session context menus (with read/unread badges, pin, rename, move to project, branch, export, archive, delete), dark/light themes, 8 accents, 6 built-in wallpapers plus custom uploaded wallpapers with adaptive readability tinting, independent chat text size and UI text scale, smooth chat animations, system tray, `Alt+Shift+H` quick-entry hotkey, clickable desktop notifications, split panes, and pop-out windows.
- **Chat & Composer**: Virtualized streaming transcript (`gpui::list`), rich inline Markdown (tables, links, code Copy/Preview HTML), live composer Markdown highlighting (`Ctrl+B` / `Ctrl+I` / `Ctrl+E` / `Ctrl+Shift+X` and `B/I/S/</>` toolbar), inline `/skill` autocomplete anywhere in the composer, `@bot` tagging and unified `@` popover (`@bot`, `@folder:`, `@file:`, `@url:`), clickable `@session:<profile>/<id>` reference pills with hover tooltips, collapsible tool and image cards, in-app image lightbox, inline video/audio player, queued follow-ups (Steer/Cancel), context compression progress indicator, reasoning effort cycler, `Ctrl+K` command palette, Model Picker, and `Ctrl+F` find bar.
- **Multi-Agent & Ops Pages**: `Agents` (Bot Studio + avatars), `Groups`, redesigned `Board` (Kanban with single-row toolbar, bot-avatar assignee filter, hide-empty-lanes toggle, collapsible task creator, lane drag-and-drop), `Routines` (schedule, edit, delivery targets, run history), `Library` (cross-chat gallery), `Inbox` / `Webhooks` / `Command Center` / `Provider Usage` (Claude, Codex, local analytics), `Skills` / `Capabilities Hub` (Skills, MCP servers, Toolsets, Plugins), `Messaging` (channels + pairing), `Voice` (STT/TTS/Live Voice), and `Settings` (including Local Models via `llama.cpp`).
- **Connections & Security**: Local gateway attach via Win32 named-pipe tickets, remote gateways over WebSocket with OAuth or session-token auth (plus custom headers such as Cloudflare Access), Hermes Cloud machines, SSH loopback tunnels, read-only discovery from Electron's `gateway-connections.json`, and token storage in Windows Credential Manager.
- **Resizable Right Sidebar**: `Overview`, ConPTY `Terminal`, `Files`, `Review` (git diff), and sandboxed WebView2 `Preview` (with automatic HTML preview support).

## Architecture (Crates)

- `crates/hermes-protocol` — OpenRPC catalog (`scripts/gen_protocol.py` from vendored `schemas/`), JSON-RPC frame classification, events, server requests, slash curation, fuzzy ranking, and session/profile types.
- `crates/hermes-theme` — Portal dark/light `color_mix` palettes, 8 accents, sidebar density metrics (`Cards` / `Slim` / `Rows`), embedded SIL OFL 1.1 fonts (`Oswald.ttf`, `MonaSans.ttf`, `NotoSansThai.ttf`), and 6 built-in wallpaper presets (`wallpaper.rs`).
- `crates/hermes-host` — Profile-aware `hermes_home()`, isolated state under `%LOCALAPPDATA%\Tinklight\`, single-instance guard, DWM dark/Mica helpers, Windows Credential Manager, tray/notifications/global hotkey (`win32_os.rs`), ConPTY ANSI terminal (`pty.rs`), workspace file tree, git review helpers, sandboxed WebView2 (`webview_win.rs`), loopback media server, audio playback/recording (`audio_win.rs`), strict `http:`/`https:` external URL guard, and rotating diagnostic log ring.
- `crates/hermes-gateway` — `hermes gateway ensure --json` attach, Win32 named-pipe ticket client (`win32_pipe.rs`), `hermes-gateway-v1` WebSocket client (`ws.rs`), HTTP ticket client (`http.rs`), remote OAuth/session-token auth (`remote_auth.rs`), SSH loopback tunnel (`ssh_tunnel.rs`), and `ConnectionRegistry`.
- `crates/hermes-ui` — Full Portal shell and pages, including `bot_mentions.rs`, `session_refs.rs`, `tool_display.rs`, `connections_page.rs`, `kanban_page.rs`, `usage_page.rs`, `capabilities_page.rs`, `local_models_page.rs`, `library_page.rs`, `ops_page.rs`, `voice_page.rs`, `overview_pane.rs`, `right_sidebar.rs`, and `primitives/` (`text_input.rs`, `selectable_text.rs`, `markdown.rs`, `chat_motion.rs`, `tooltip.rs`, `icons.rs`).
- `crates/tinklight` — Binary `tinklight.exe` with embedded Win32 PE icon & `VERSIONINFO` metadata (`build.rs` + `hermes.rc`), gateway supervisor (`supervisor.rs`), RPC action handlers (`rpc_actions/{chat,media,ops,pages,usage}.rs`), startup timing telemetry, and CLI flags (`--profile <name>`, `--session <id>`, `--popout`, `--smoke-gateway`, `--ws-url <url>`).

## Build & Verify (Windows 11)

`scripts/cargo-win.cmd` activates MSVC BuildTools (`vcvars64.bat`) if MSVC isn't already on `PATH`:

```powershell
# Tests
scripts\cargo-win.cmd test --workspace

# Clippy (strict; required by CI)
scripts\cargo-win.cmd clippy --workspace --all-targets -- -D warnings

# Release build
scripts\cargo-win.cmd build --release -p tinklight

# Install release exe to %LOCALAPPDATA%\Programs\Tinklight + Start Menu shortcut
powershell -ExecutionPolicy Bypass -File scripts\install-win.ps1 -Force

# Headless gateway smoke check (prints JSON timings)
.\target\release\tinklight.exe --smoke-gateway

# Open a pop-out window on a specific profile + session
.\target\release\tinklight.exe --popout --profile default --session <id>

# Regenerate OpenRPC + slash catalog
python scripts\gen_protocol.py --hermes-repo <path-to-hermes-agent>
```

## Arch Linux + Remote SSH Setup

Build and install the native Arch package directly from a clone of this repo:

```bash
cd packaging/arch
makepkg -si
# Or run: ./scripts/install-arch.sh
```

Dependencies declared in `packaging/arch/PKGBUILD` include Wayland/X11, Vulkan, fontconfig/freetype2, OpenSSL, and OpenSSH (plus optional `xdg-desktop-portal` for file picker dialogs).

To connect Arch Linux to your main Windows 11 Hermes machine over SSH:

1. Enable **OpenSSH Server** on Windows 11 (`sshd`) and add your Arch public key (`C:\ProgramData\ssh\administrators_authorized_keys` for admin accounts, or `%USERPROFILE%\.ssh\authorized_keys`).
2. Ensure `hermes` is on the system `PATH` and the gateway is running in your Windows user session.
3. Open **Tinklight → Connections → Add SSH host**, enter the Windows PC's label, host/IP, SSH user, optional port, and optional key path, then click **Save & Connect**.
4. Tinklight attaches via `ssh <host> hermes gateway tickets --serve --json` and opens a dynamic loopback tunnel so chat, skills, agents, routines, board, and settings all work remotely.

## Shortcuts

- `Ctrl+K` — Command palette
- `Ctrl+N` — New chat
- `Ctrl+B` — Toggle Chats sidebar *(outside composer; inside composer wraps `**bold**`)*
- `Ctrl+I` — Wrap `*italic*` in composer
- `Ctrl+E` — Wrap `` `code` `` in composer
- `Ctrl+Shift+X` — Wrap `~~strikethrough~~` in composer
- `Ctrl+W` — Close active tab (or middle-click tab)
- `Ctrl+Tab` / `Ctrl+Shift+Tab` — Cycle tabs
- `Ctrl+1..9` — Jump to tab
- `Ctrl+F` — Find in transcript
- `Ctrl+=` / `Ctrl+-` / `Ctrl+0` — Increase, decrease, or reset chat text size
- `Ctrl+\` — Toggle right Tools pane
- `Alt+Shift+H` — Global quick-entry hotkey
- `Esc` — Close overlay, exit message Select mode, or interrupt a live turn

## Notes

- For contributor and agent guidelines, see [AGENTS.md](AGENTS.md).
- `Cargo.toml` aliases `gpui` to `gpui-ce = "0.3.0"` because upstream `gpui-macros 0.3.0` calls unstable `str::trim_prefix` on stable `rustc 1.99.1`.
- Never writes to Electron's `gateway-connections.json` or `ui-preferences.json`; remote tokens are stored in Windows Credential Manager (`Tinklight:conn:<id>`) or, on Linux, the keyring via `secret-tool` (libsecret). Without a working Linux keyring, new app-owned tokens are not saved (no plaintext fallback); existing legacy token files are still read. Connections shared with Hermes keep using its token file.
- Pushes to `main` that pass CI automatically update the rolling `latest` GitHub pre-release; `v*` tags create full versioned releases.

## License

MIT License — see [LICENSE](LICENSE). Third-party attributions (Hermes Agent MIT, SIL OFL 1.1 fonts, `gpui-ce` Apache-2.0, and key Rust dependencies) are documented in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
