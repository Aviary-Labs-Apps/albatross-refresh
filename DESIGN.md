# DESIGN.md — Albatross Refresh Control

This document defines the visual design system, color palette, typography, and component tokens for **Albatross Refresh Control**. AI agents implementing or modifying UI code (especially `crates/albatross-app/ui/*.slint`) must treat this file as the single source of truth.

---

## Brand Icon Assets

| File | Background Surface | Where Used |
|---|---|---|
| `assets/icons/albatross-dark-square.webp` | Dark (`#0F1417`, `#161D22`, dark OS panels) | Dark mode About modal logo (default), dark OS tray |
| `assets/icons/albatross-light-square.webp` | Light (`#F6F8F9`, `#FFFFFF`, light OS panels) | Light mode About modal logo, light OS tray |

Do not invent, redraw, or replace these files with inline SVG paths or emoji. Always preserve aspect ratio.

## 1. Visual Direction

* **Palette Family:** Muted slate-teal accent on neutral cool-graphite surfaces. Designed to sit cleanly beside the rest of the **Aviary Labs** ecosystem (distinct from the org's blue-purple, Magpie's warm tones, and Tandem's lime green).
* **Mood:** Calm, crisp, native, zero neon glow. No heavy drop shadows in dark mode.
* **Default Theme:** **Dark mode** (`ThemePreference::Dark`), with full support for **Light** and **Follow System**.
* **Contrast:** All foreground/background and accent/text pairings meet **WCAG AA** contrast requirements in both themes.

---

## 2. Color Tokens

| Token (Slint) | CSS / Doc Token | Dark *(Default)* | Light | Usage |
|---|---|---|---|---|
| `bg_canvas` | `bg-canvas` | `#0F1417` | `#F6F8F9` | Window background (OLED-friendly in dark) |
| `bg_surface` | `bg-surface` | `#161D22` | `#FFFFFF` | Settings cards and grouped sections |
| `bg_elevated` | `bg-elevated` | `#1F2830` | `#EDF1F4` | Hover states, dropdown menus, slider tracks |
| `border_subtle` | `border-subtle` | `#2A353E` | `#D5DDE3` | 1px hairlines, card borders, dividers |
| `text_primary` | `text-primary` | `#E6EDF2` | `#161E24` | Headings, active Hz readout, labels |
| `text_secondary` | `text-secondary` | `#94A5B2` | `#52626E` | Helper text, battery %, inactive modes |
| `accent_primary` | `accent-primary` | `#4DB6AC` | `#0E7C73` | Active toggles, slider fills, High-Hz (AC) indicator |
| `accent_hover` | `accent-hover` | `#64C7BE` | `#0B665F` | Interactive hover state |
| `on_accent` | `on-accent` | `#0B1413` | `#FFFFFF` | Text/icons placed on primary accent fills |
| `status_eco` | `status-eco` | `#7E9EB3` | `#45687F` | 60 Hz / power-saving mode active indicator |
| `status_threshold` | `status-threshold` | `#D4A359` | `#9E6E1E` | Battery threshold armed or triggered (muted ochre) |

### Semantic Status Usage
* **High Hz / AC Connected:** `accent_primary`
* **Eco / 60 Hz on Battery:** `status_eco`
* **Battery Threshold Armed (on battery, above threshold):** `status_threshold`

Avoid harsh red/alarm colors for normal battery-saving transitions.

---

## 3. Typography

| Role | Font Family | Size | Weight | Notes |
|---|---|---|---|---|
| **Wordmark & About Header** | `Fraunces` | `20px` / `30px` | `600` (SemiBold) | Bundled static TTFs (SemiBold & SemiBold Italic); About modal only |
| **Section Headers** | System sans-serif | `12px` | `600` (SemiBold) | Uppercase, `0.06em` letter-spacing, `text_secondary` |
| **Labels & Active Values** | System sans-serif | `14px` | `500` (Medium) | `text_primary` |
| **Helper Text & Subtitles** | System sans-serif | `12px` | `400` (Regular) | `text_secondary` |

*System sans-serif:* `Segoe UI Variable` on Windows 11, desktop default sans-serif on Linux.

---

## 4. Layout & Geometry

* **Settings Window Size:** `460 × 644 px` initial (min `420 × 520 px`).
* **Outer Padding:** `20px`.
* **Card Gap:** `16px` vertical spacing between cards.
* **Inner Card Padding:** `16px`.
* **Corner Radii:**
  * Cards (including the display status header card): `10px`
  * Dropdowns / Inputs / Buttons: `6px`
  * Toggles / Threshold readout badge: `999px`
* **Borders:** `1px` solid `border_subtle` on cards and elevated inputs.

---

## 5. Slint Implementation Notes

1. Define all color tokens in `crates/albatross-app/ui/theme.slint` inside an exported `global Theme` with an `in-out property <bool> is_dark: true;`.
2. Every component in `components.slint` and `settings.slint` must reference `Theme.*` tokens—**never hardcode hex colors** outside `theme.slint`.
3. Toggling between `Dark`, `Light`, and `System` must update `Theme.is_dark` live without restarting the app or recreating the window.
4. Keep the window strictly on-demand: create it when opened from the tray and drop it on close.
