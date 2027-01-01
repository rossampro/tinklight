# AGENTS.md — Tinklight

Guide for coding agents working in the Tinklight repository.

## Project Overview & Branding

- **Tinklight** is an unofficial native Rust desktop client for [Hermes Agent](https://github.com/NousResearch/hermes-agent) (not affiliated with Nous Research).
- Built with `gpui-ce 0.3.0` (DirectX 11 on Windows 11; Wayland/X11 + Vulkan on Linux/Arch) and `tokio`.
- Display branding: **Tinklight** (`T` when nav rail is collapsed), binary `tinklight` / `tinklight.exe`, repo `https://github.com/rossampro/tinklight`, default branch `main`, MIT License.

## Workspace Map

```text
Cargo.toml                          Workspace manifest (aliases gpui -> gpui-ce 0.3.0)
crates/
  hermes-protocol/                  OpenRPC catalog, JSON-RPC frames, events, server requests,
                                    fuzzy ranking, slash curation, session/profile types
  hermes-theme/                     Portal dark/light palettes, 8 accents, sidebar metrics,
                                    embedded SIL OFL 1.1 fonts, 6 built-in wallpaper presets
  hermes-host/                      OS services: paths, single-instance guard, Win32 tray/hotkey/
                                    notifications/DWM, Credential Manager, ConPTY terminal,
                                    fs_tree, git helpers, WebView2 (wry), media_server, audio_win,
                                    strict external URL guard
  hermes-gateway/                   Gateway attach (`ensure.rs`), Win32 named-pipe ticket client,
                                    `hermes-gateway-v1` WS client, HTTP client, SSH loopback tunnel,
                                    remote OAuth/session-token auth (`remote_auth.rs`), ConnectionRegistry
  hermes-ui/                        GPUI UI shell & pages:
    app_view.rs                     Root view, keyboard shortcuts, floating overlays/context menus
    shell_nav.rs                    Global nav rail (wordmark: TINKLIGHT / T)
    shell_titlebar.rs               Custom titlebar, scrollable tabs, tab context menu
    shell_sidebar.rs                Machines / Agents / Chats sidebar, floating session context menu
    shell_statusbar.rs              Bottom status bar
    chat_views.rs                   Virtualized transcript, composer, inline /skill & @ popovers
    bot_mentions.rs                 @bot handle resolution, self-exclusion, api_text notes
    session_refs.rs                 @session:<profile>/<id> inline linkification & pills
    tool_display.rs                 Tool card verbs/targets, expandable drawers, image gating
    kanban_page.rs                  Kanban board, bot-avatar assignee filter, lane drag-and-drop
    connections_page.rs             Saved gateways, OAuth/token editor, Hermes Cloud, Web Access
    usage_page.rs                   Provider usage stats (Claude / Codex / local analytics)
    capabilities_page.rs            Skills, MCP servers, Toolsets, Plugins
    local_models_page.rs            llama.cpp runtime & HF GGUF manager
    library_page.rs                 Cross-chat artifacts gallery
    ops_page.rs                     Inbox, Webhooks, Command Center
    voice_page.rs                   STT, TTS, Live Voice
    bot_pages.rs                    Agents (Bot Studio) & Groups
    overview_pane.rs                Right sidebar Overview pane
    right_sidebar.rs                Resizable right pane (Overview, Terminal, Files, Review, Preview)
    pages.rs / settings_extra.rs    Routines, Messaging, Settings (incl. themes & wallpapers)
    state.rs                        AppState, UiPreferences, atomic JSON persistence
    primitives/                     text_input (Markdown highlighting), selectable_text, markdown,
                                    chat_motion, icons, tooltip
  tinklight/                        Binary crate: main.rs, supervisor.rs, build.rs, hermes.rc,
                                    assets/icon.{ico,png}, rpc_actions/{chat,media,ops,pages,usage}.rs
packaging/
  windows/tinklight.iss             Inno Setup 6 per-user installer script
  arch/{PKGBUILD,tinklight.desktop} Arch Linux package & desktop entry
schemas/                            Vendored gateway OpenRPC & slash registry JSON
scripts/
  cargo-win.cmd                     MSVC vcvars64 wrapper for Windows builds
  install-win.ps1                   Installs release exe to %LOCALAPPDATA%\Programs\Tinklight
  install-arch.sh                   Runs makepkg -si in packaging/arch
  gen_protocol.py                   Regenerates crates/hermes-protocol catalog from schemas/
.github/workflows/
  ci.yml                            CI on push/PR to main (required status check: `windows`)
  release.yml                       Automatic rolling `latest` pre-release on main + `v*` tag releases
```

## Build, Test, Lint & Install

On **Windows PowerShell 5.1**, chain commands with `;` and check `$LASTEXITCODE` (do **not** use `&&` or `||`):

```powershell
# Tests
cargo test --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# Strict clippy (must pass before pushing to main)
cargo clippy --workspace --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# Release build
cargo build --release -p tinklight; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# Install locally & relaunch if running
powershell -ExecutionPolicy Bypass -File scripts\install-win.ps1 -Force

# Regenerate protocol catalog
python scripts\gen_protocol.py --hermes-repo <path-to-hermes-agent>
```

If MSVC isn't already on `PATH`, prefix cargo commands with `scripts\cargo-win.cmd`. On Linux/Arch, use `./scripts/install-arch.sh`.

## Semantic Versioning

- Follow [Semantic Versioning](https://semver.org/) for all changes. In each PR, state the release impact: **patch** for backward-compatible fixes, **minor** for backward-compatible features, **major** for breaking changes, or **none** for changes that do not affect the shipped product.
- While Tinklight is on `0.x`, use the next minor version for breaking changes and call them out explicitly in the PR and release notes, including any migration needed. Starting at `1.0.0`, use a major bump for breaking changes.
- Classify each PR, but bump the version only when preparing a release. Update the workspace version in `Cargo.toml` and refresh `Cargo.lock` together. The versioned release tag must match (`vMAJOR.MINOR.PATCH`); the rolling `latest` tag is not a SemVer release.

## Critical Invariants & Pitfalls

1. **Config Isolation & Unit Tests**
   - Tinklight state lives exclusively in `%LOCALAPPDATA%\Tinklight\` (never write to Electron's `gateway-connections.json` or `ui-preferences.json`).
   - `UiPreferences::save()` and `ConnectionRegistry::save()` are **no-ops under `#[cfg(test)]`** so tests cannot overwrite the user's live config. Always test persistence using `load_from_path` / `save_to_path` with temp directories.
   - Persist JSON atomically (write `.json.tmp` then rename) as **UTF-8 without BOM**. PowerShell 5.1 `Set-Content -Encoding UTF8` adds a BOM that breaks `serde_json`.

2. **CI & Releases**
   - Keep the job name **`windows`** unchanged in `.github/workflows/ci.yml` — branch protection requires it.
   - Run `cargo clippy --workspace --all-targets -- -D warnings` before every push. Recent CI failures came solely from clippy lints (`manual_strip`, `field_reassign_with_default`).
   - Pushes to `main` that pass `CI` automatically trigger `.github/workflows/release.yml` (`workflow_run`), updating the rolling `latest` pre-release with `Tinklight-Setup-x86_64.exe`, `tinklight-windows-x86_64.zip`, `tinklight-linux-x86_64.tar.gz`, and `SHA256SUMS.txt`.
   - Pushing a `v*` tag creates a full versioned GitHub Release.
   - Both workflows share `Swatinem/rust-cache@v2` keys (`tinklight-windows`, `tinklight-linux`).

3. **Protocol & RPC Contracts**
   - Cross-check RPC parameter names against `schemas/gateway-contract.openrpc.json` (for example, `inbox.read` expects `{ session_id, read: bool, profile }`, **not** `unread`).
   - Keep `@bot` handle rules in `crates/hermes-ui/src/bot_mentions.rs` aligned with Hermes Desktop (`default` → `@hermes` unless a real `hermes` profile exists).
   - Non-`shared-` remote OAuth connections must key saved tokens by `conn.id` in `crates/hermes-gateway/src/remote_auth.rs`, and `GatewayWsClient` must forward `extra_headers` (e.g., Cloudflare Access), bearer/session tokens, and `Sec-WebSocket-Protocol: hermes-gateway-v1`.

4. **GPUI & UI Performance**
   - `Cargo.toml` aliases `gpui` to `gpui-ce = "0.3.0"` (upstream `gpui-macros 0.3.0` uses unstable `str::trim_prefix` on stable rustc).
   - Use `hermes_theme::ui_px(...)` for UI chrome scaling; keep chat transcript and composer on the independent chat font size setting.
   - Do not clone full transcripts or image buffers per frame. Keep blocking I/O, `git` subprocesses, and Credential Manager reads off the UI render thread.
   - Mount floating context menus and overlays at the root in `app_view.rs` with click-outside backdrops so they hover above content instead of pushing rows down.

5. **Security**
   - Keep strict `http:` / `https:` URL validation in `crates/hermes-host/src/external.rs` and loopback validation for local gateway and media servers.
   - Store remote tokens in Windows Credential Manager (`Tinklight:conn:<id>`); never commit secrets, tokens, or third-party OAuth client credentials.

6. **Windows Packaging**
   - Keep the Inno Setup `AppId` fixed in `packaging/windows/tinklight.iss` so upgrades replace in-place.
   - Install per-user to `%LOCALAPPDATA%\Programs\Tinklight` (no UAC prompt), close running `tinklight.exe` before copying, and never delete `%LOCALAPPDATA%\Tinklight` on upgrade/uninstall.
