# Albatross Refresh Control — Development Plan

This document serves as the architectural source of truth for **Albatross Refresh Control**. AI agents and contributors should reference this file before implementing any task in `tasks/`.

---

## 1. Core Principles

1. **Event-Driven Only:** Never poll battery level or AC status on a timer. Subscribe to OS power/D-Bus events.
2. **On-Demand UI:** The settings window must be created when requested from the tray and dropped/destroyed when closed. When closed, only the headless event loop and tray icon remain active.
3. **Built-In Panel First:** Default to managing only the internal laptop display. External monitors must be explicitly enabled by the user.
4. **Safe Mode Switching:** Never apply a refresh rate that isn't explicitly reported as supported at the *current* active resolution, bit depth, and scaling configuration. Always preserve multi-monitor coordinates and orientation.
5. **Strict Separation of Concerns:** Keep decision logic completely isolated from OS APIs and UI frameworks so it can be unit-tested deterministically.

---

## 2. Cargo Workspace Architecture

```text
crates/
├── albatross-core/       # Pure Rust library (NO OS/UI dependencies)
│   ├── state.rs          # PowerState, DisplayMode, DecisionState
│   ├── rules.rs          # Pure refresh-rate decision engine + hysteresis
│   ├── debounce.rs       # Debounce helper logic (clock-injected for tests)
│   └── config.rs         # TOML schema, validation, defaults, atomic read/write
│
├── albatross-platform/   # OS abstractions and platform implementations
│   ├── lib.rs            # Traits: PowerMonitor, DisplayBackend, SingleInstance
│   ├── windows/          # Win32 hidden message window, PowerSettingNotification, Enum/ChangeDisplaySettings
│   └── linux/            # upower_dbus (zbus), GNOME Mutter D-Bus, KDE kscreen-doctor, wlroots, x11rb
│
└── albatross-app/        # Executable: CLI, background loop, tray, Slint UI
    ├── cli.rs            # `status`, `list-modes`, `apply`, and default daemon mode
    ├── daemon.rs         # Event loop coordinating PowerMonitor, rules, DisplayBackend
    ├── tray.rs           # tray-icon menu and status formatting
    └── ui/               # Slint `.slint` definitions, theme tokens, view bindings
```

---

## 3. Refresh-Rate Decision Rules

Given a `PowerState { ac_connected: bool, battery_percent: Option<u8>, lid_open: bool, display_on: bool }` and a display's `DisplayRule`:

1. If `paused == true` or `rule.enabled == false` or `display_on == false`: **No change.**
2. **AC Connected (`ac_connected == true`):**
   * Target = `rule.ac_target_hz` (defaults to `max_supported_hz`).
3. **On Battery (`ac_connected == false`):**
   * If `rule.threshold_enabled == false`:
     * Target = `rule.dc_target_hz` (defaults to `60`, or lowest available >= 60).
   * If `rule.threshold_enabled == true`:
     * **Hysteresis (2% buffer):**
       * If currently in *High* state and `battery_percent < rule.threshold_percent` → switch to **Low** (`dc_target_hz`).
       * If currently in *Low* state and `battery_percent >= rule.threshold_percent + 2` → switch to **High** (`ac_target_hz`).
       * Otherwise, hold current state.
4. **Debounce:** Wait `400ms` after an AC/DC transition before applying, resetting the timer if another transition arrives (prevents USB-C PD renegotiation flicker).
5. **Idempotency:** If `target_hz == current_hz`, do not invoke the display backend.

---

## 4. Phased Roadmap

| Phase | Task File | Goal |
|---|---|---|
| 1 | `tasks/01-workspace-and-core-rules.md` | Cargo workspace, `albatross-core` types, rule engine, hysteresis, debounce, unit tests |
| 1 | `tasks/02-config-and-cli.md` | Atomic TOML config and headless CLI (`status`, `list-modes`, `apply`) |
| 2 | `tasks/03-windows-platform-backend.md` | Windows 11 `PowerMonitor` (hidden message window) and `DisplayBackend` |
| 3 | `tasks/04-linux-power-and-display-backends.md` | Linux `upower_dbus` monitor and trait-based display backends (Mutter, KDE, wlroots, X11) |
| 4 | `tasks/05-tray-and-lifecycle.md` | System tray (`tray-icon` / `ksni`), single-instance lock, auto-launch, daemon loop |
| 4 | `tasks/06-settings-ui-slint.md` | On-demand Slint settings window with exact dark/light slate-teal design system |
| 5 | `tasks/07-packaging-and-polish.md` | Edge-case verification, idle profiling, Windows/Linux packaging |

---

## 5. Design Tokens (Slate-Teal Palette)

| Token | Dark *(Default)* | Light | Usage |
|---|---|---|---|
| `bg-canvas` | `#0F1417` | `#F6F8F9` | Window background |
| `bg-surface` | `#161D22` | `#FFFFFF` | Settings cards / sections |
| `bg-elevated` | `#1F2830` | `#EDF1F4` | Hover states, dropdowns, tracks |
| `border-subtle` | `#2A353E` | `#D5DDE3` | 1px hairlines and dividers |
| `text-primary` | `#E6EDF2` | `#161E24` | Headings, active Hz readout, labels |
| `text-secondary` | `#94A5B2` | `#52626E` | Helper text, battery %, inactive labels |
| `accent-primary` | `#4DB6AC` | `#0E7C73` | Active toggles, sliders, AC / High-Hz |
| `accent-hover` | `#64C7BE` | `#0B665F` | Interactive hover state |
| `on-accent` | `#0B1413` | `#FFFFFF` | Foreground on accent fills |
| `status-eco` | `#7E9EB3` | `#45687F` | 60 Hz / power-saving active badge |
| `status-threshold` | `#D4A359` | `#9E6E1E` | Battery threshold armed/triggered |

*Typography:* **Fraunces** for the app wordmark and About header only. Native system sans-serif (`Segoe UI Variable` on Windows 11, desktop default sans on Linux) for all UI controls and body copy.