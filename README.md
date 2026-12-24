<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/icons/albatross-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/icons/albatross-light.png">
    <img alt="Albatross Refresh Control logo" src="assets/icons/albatross-dark.png" width="96">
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
└── crates/
    ├── albatross-core/
    ├── albatross-platform/
    └── albatross-app/
```

---

## AI Disclosure

This project is planned, architected, and developed with the assistance of AI coding and design tools (**Gemini** for architecture planning, naming, and task specification; **Claude Code + Flint 1.1** for iterative implementation and code review). All architectural decisions, hardware verification, testing, and final code reviews are performed by the project maintainer.
