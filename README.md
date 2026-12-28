<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/icons/albatross-dark-square.webp">
    <source media="(prefers-color-scheme: light)" srcset="assets/icons/albatross-light-square.webp">
    <img alt="Albatross Refresh Control logo" src="assets/icons/albatross-dark-square.webp" width="160">
  </picture>
  <h1>Albatross Refresh Control</h1>
  <p>Event-driven laptop refresh rate switching for Windows 11 and Linux.</p>
</div>

**Albatross Refresh Control** (*Albatross*) is a lightweight, native, event-driven system tray utility for laptops with high refresh rate displays on **Windows 11** and **Linux**. Part of the **Aviary Labs** ecosystem.

Albatross automatically adjusts your laptop display's refresh rate based on power state and optional battery charge thresholds—giving you silky-smooth high refresh rates when plugged in and extended battery endurance when unplugged, with near-zero idle CPU and power draw.

---

## Goals

* **Zero Polling, Minimal Overhead:** 100% event-driven power and battery monitoring. No background polling loops, no embedded browser/WebView runtime, and an on-demand settings window that is created when opened and destroyed when closed.
* **Smart Power Rules:**
  * **Plugged in (AC):** Switch to the display's maximum supported refresh rate by default (or a user-defined value).
  * **On Battery (DC):** Switch to 60 Hz by default (or a user-defined value).
  * **Battery Threshold (Optional):** Keep the high refresh rate on battery until charge drops below a user-defined percentage (e.g., 80%), complete with debounce and hysteresis so loose chargers or borderline percentages never cause display flicker.
* **Native & Performant:** Compiled Rust core and native system tray integration with a lightweight declarative UI.
* **Clean UX:** Dark mode by default (with Light and Follow System options), optional launch at OS login, and built-in laptop panel targeting by default so external monitors stay undisturbed unless opted in.

---

## Tech Stack

| Layer | Technology |
|---|---|
| **Core Language** | Rust (Cargo workspace: `core`, `platform`, `app`) |
| **UI Framework** | [Slint](https://slint.dev/) (compiled declarative UI, zero WebView overhead) |
| **Windows 11 Power & Display** | `windows-sys` (`RegisterPowerSettingNotification`, `ChangeDisplaySettingsEx`, `EnumDisplaySettings`) |
| **Linux Power Events** | `upower_dbus` over `zbus` (system D-Bus signals) |
| **Linux Display Backends** | `org.gnome.Mutter.DisplayConfig` (GNOME Wayland), `kscreen-doctor` (KDE Plasma), `wayland-protocols-wlr` (wlroots/Sway/Hyprland), `x11rb` RandR (X11 fallback) |
| **System Tray** | `tray-icon` (native Win32 on Windows; `ksni` StatusNotifierItem on Linux) |
| **OS Startup & Theme** | `auto-launch`, `dark-light` |
| **Configuration** | Atomic TOML (`serde` + `toml`) in `%APPDATA%` / `$XDG_CONFIG_HOME` |

---

## Repository Structure

```text
albatross-refresh/
├── README.md
├── PLAN.md          # Architectural blueprint & phased roadmap
├── AGENTS.md        # Engineering standards, Git workflow, and AI agent rules
├── tasks/           # Scoped task prompts for iterative development
│   ├── 01-workspace-and-core-rules.md
│   ├── 02-config-and-cli.md
│   ├── 03-windows-platform-backend.md
│   ├── 04-linux-power-and-display-backends.md
│   ├── 05-tray-and-lifecycle.md
│   ├── 06-settings-ui-slint.md
│   └── 07-packaging-and-polish.md
├── packaging/
└── crates/
    ├── albatross-core/
    ├── albatross-platform/
    └── albatross-app/
```

---

## Build Commands

All commands are run from the repository root.

```bash
cargo build --release                 # release build (acceptance criterion)
cargo test                         # unit tests across the workspace
cargo fmt --check                   # formatting gate
cargo clippy --all-targets -- -D warnings   # lint gate
```

Regenerate the packaging icons (uses Pillow when reading `.webp`
sources; pure standard-library Python for RGBA `.png` inputs):

```bash
python3 packaging/generate_icons.py
```

## Install

### Windows (Inno Setup)

For a ready-to-install Windows build, download `albatross-setup.exe`
from the project's [GitHub Releases](https://github.com/Aviary-Labs-Apps/albatross-refresh/releases).
Tagged releases build and attach the installer automatically.

To build the installer yourself:

1. Build the release binary: `cargo build --release`.
2. Embed the packaging icon into the `.exe` (the `.ico` cannot
   auto-switch light/dark, so the high-contrast variant was chosen
   for mixed wallpapers):
   `rcedit target\release\albatross-app.exe --set-icon=assets\packaging\albatross.ico`
3. Compile the installer:
   `"C:\Program Files\Inno Setup 7\ISCC.exe" packaging\windows\albatross.iss`

The installer defaults to `C:\Program Files\Albatross` and shows a
directory-selection page so you can choose another folder. Installing
in Program Files requires administrator approval. A Start Menu shortcut
is created by default; creating a desktop shortcut is optional in the
installer.

### Linux

Packaging definitions and notes: `packaging/linux/albatross.desktop`
and `packaging/linux/packaging-notes.md` (covers `.deb`, `.rpm`,
and AUR `PKGBUILD`; Flatpak is intentionally not offered).

Manual install:

```bash
for d in 16x16 32x32 48x48 64x64 128x128 256x256 512x512; do
  mkdir -p ~/.local/share/icons/hicolor/$d/apps
  cp assets/packaging/icons/hicolor/$d/apps/albatross.png ~/.local/share/icons/hicolor/$d/apps/
done
cp packaging/linux/albatross.desktop ~/.local/share/applications/
update-desktop-database ~/.local/share/icons/hicolor
```

## Idle Resource Usage

With the settings window closed, the daemon is event-driven: it
subscribes to OS power/D-Bus signals and has no polling loops. The
settings window is created only when requested and dropped on close.

To capture measurements on a Windows 11 machine, run (from the
repository root):

```powershell
pwsh -File packaging/measure_idle.ps1
```

Design targets: idle CPU near 0.0% and a RAM footprint in the
single-digit MB range.

---

## License

Albatross is licensed under the MIT License. See [LICENSE](LICENSE).

---

## AI Disclosure

This project is planned, architected, and developed with the assistance of AI coding and design tools (**Gemini** for architecture planning, naming, and task specification; **Claude Code + Flint 1.1** for iterative implementation and code review). All architectural decisions, hardware verification, testing, and final code reviews are performed by the project maintainer.
