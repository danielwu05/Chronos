# Chronos

**Real digital self-control: offline-first, and impossible to bypass on impulse.**

Chronos limits the time you spend on distracting apps, websites, videos and games, and blocks them once the daily
quota runs out. What sets it apart from ordinary blockers is **asymmetry**: tightening a rule takes effect immediately,
while loosening one goes through friction (challenges, waiting periods, a contract). The obvious escape routes are
protected too: closing the app, changing the clock, uninstalling, switching browsers, or becoming admin.

> Status: used daily on **Linux (Arch + Hyprland/Wayland)**. For the current version, see the
> [releases](https://github.com/danielwu05/Chronos/releases). Windows 10+ and Android are on the roadmap.

---

## Implemented features

### Rules and quotas
- **Block groups** of apps, sites, games and video types, with a daily quota per weekday, schedules and holidays.
- **Whitelist mode:** only what is allowed works during the period.
- **Conflict detection** between groups (same normalized identity, overlapping days).
- **Quarantine:** newly detected apps are queued for you to classify.
- **Undo rule deletion** and a search box in settings.

### Detection
- Active window (Hyprland/`hyprctl`, XWayland), processes (`sysinfo`), and media playing in the background (MPRIS/`playerctl`).
- **Chrome and Firefox extensions:** they track time per site or tab, enforce blocks inside the page, and talk to the
  local daemon.
- **YouTube:** videos are classified by type (including custom types and live streams), with controlled exemptions.
- **Game stores:** Steam (including the store **tag** filter, through the local proxy), Lutris, Heroic and itch.io.

### Enforcement
- Full-screen block overlay, media pause, and closing the app.
- **Local HTTPS proxy** (`chronos_proxy`) that filters pages and APIs (e.g. Steam tags).
- **Desktop pill:** a mini panel (Wayland layer-shell) that shows the time left, opened with the global shortcut `Alt+Shift+C`.
- Tray icon and notifications.

### Anti-cheat
- **Ratchet mode:** tightening applies instantly; loosening requires a challenge (typed texts, waiting) and is
  forbidden while **Nuke** is active.
- **Vault** (`chronos_vault`) holding the protected state, plus a **tamper-attempt log**.
- **Trusted time:** system clock changes don't affect it.
- **System guard** (`system/guard/chronos-guard`, runs as root): protects the installation, the hosts file and the
  browser policies, and blocks the guest session.
- **Admin contract:** for the contract's duration, accounts lose sudo/admin rights. In **self-control** mode this covers
  every human account and locks root login; in **parental** mode only the child's account is affected. An allowlist keeps
  maintenance working, and the exact previous state is restored when the contract ends.
- Uninstalling is blocked while anti-cheat is active.

### Adult content filter
- **In-browser AI:** an NSFW classifier (NSFWJS/MobileNetV2) that runs locally inside the extension, plus filters for X/Twitter.
- **Whole-screen AI (beta, Hyprland only):** expect false positives/negatives and occasional over-sized covers. The same model, reimplemented in Rust, scans the active window and covers only the image region.
  When you switch windows the cover goes up before the scan runs, and rapid bursts of switching count as a bypass attempt.

### Focus and well-being
- **Pomodoro** and **focus sessions**, with in-browser focus filters (HUD).
- **Grayscale:** manual, scheduled, or progressive as bedtime approaches (the **wind-down hour**).
- **Goal streaks**, **analytics**, and usage history.
- **Backup** (export/import).

### Distribution
- One-line installer, **signed auto-updates** (Ed25519), and a signed Firefox XPI that updates itself.
- UI in **Portuguese, English, Simplified Chinese and Traditional Chinese**.

---

## Tech stack

| Layer | Technology |
|---|---|
| UI | **Flutter** (Linux desktop, Material 3), `window_manager`, `tray_manager`, Phosphor Icons, i18n via `.arb`/`gen-l10n` |
| Core / daemon | **Rust**: rules engine, detection, proxy, screen AI, pill |
| Bridge | **flutter_rust_bridge** 2.13 (generated FFI) |
| Storage | Embedded **SQLite** (`rusqlite`, WAL), local-first |
| Networking | `tokio`, `rustls`/`tokio-rustls`, `openssl` (local proxy certificate) |
| Wayland | `smithay-client-toolkit` (layer-shell for the pill and the cover), `hyprland_toplevel_export_v1` (per-window capture), `fontdue` |
| AI | Custom MobileNetV2 inference (TF.js format) in Rust; NSFWJS in the extensions |
| Extensions | JavaScript, Manifest V3 (Chrome) plus a Firefox build, kept in sync |
| System | Bash (root guard), systemd user service, polkit/sudoers, `grim`, `playerctl`, `hyprctl`, `pw-dump` |

## Project tooling

- **Build & CI:** GitHub Actions (`.github/workflows/release.yml`). Pushing a `vX.Y.Z` tag builds, tests, signs and
  publishes a release; `scripts/release.sh X.Y.Z` bumps the version and creates that tag.
- **Tests:** `cargo test` (Rust, including fake-root tests for the guard), `flutter test` (widgets, legibility,
  overflow, style lint) and `flutter analyze`.
- **Development:** `scripts/dev.sh` runs a debug build alongside the installed release, with separate data and ports.
- **AI-assisted workflow:** **Claude Code** plans (specs in `docs/superpowers/specs/`, handoffs in `docs/`) and reviews;
  the **Antigravity CLI** implements. See `CLAUDE.md`.

---

## Installation (Linux x86_64)

```bash
curl -fsSL https://github.com/danielwu05/Chronos/releases/latest/download/install.sh | bash
```

The installer verifies the signature and installs to `~/.local/share/chronos/app`. On first launch the app sets up the
daemon, the browser extensions and, with your permission, the system guard.

**Requirements:** Hyprland is the primary environment, and the screen AI and the pill need Wayland/Hyprland. `grim`
and `playerctl` are also required.

## Development

```bash
flutter pub get
scripts/dev.sh              # build and run the debug app (separate profile)
scripts/dev.sh --browser    # also open a dev Chromium with the extension
cd rust && cargo test --lib # core tests
flutter test && flutter analyze
```

Layout: `lib/` (Flutter), `rust/` (core plus the `chronos_proxy` and `chronos_vault` binaries), `chronos_extension/`
and `chronos_extension_firefox/`, `system/guard/` (root helper), `scripts/`, `docs/` (specs, plans, handoffs).

---

## Roadmap

**Cross-platform** (the platform layer is already in place in `rust/src/platform/` and `lib/platform/`)
- **Windows 10 (1809) or later:** the guard as a Windows service, DXGI screen capture, and the admin contract via the
  Administrators group and UAC ([spec](docs/superpowers/specs/2026-11-22-windows-port-design.md)).
- **Android**, then **macOS/iOS**.
- **Cross-device sync:** local-first, over the local network, Bluetooth LE, or a cloud folder the user owns
  (Drive/Nextcloud/WebDAV), end-to-end encrypted. Time spent at once on two devices in the same group counts only once.

**Quality of life** ([plan](docs/superpowers/plans/2026-11-21-qol-roadmap.md))
- Per-group icons, a block reason, "intention before opening", rule suggestions.
- Auto-hide the pill in fullscreen or while screen sharing, a weekend time bank, ready-made schedules with a
  weekly calendar, CSV history export.
- Visual automation editor (triggers → conditions → actions), still under discussion.
