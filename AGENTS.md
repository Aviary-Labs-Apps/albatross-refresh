# AGENTS.md — Engineering & Workflow Standards

This file governs how AI coding agents (**Claude Code + Flint 1.1**) operate in the **Albatross Refresh Control** repository. Follow every rule strictly.

---

## 1. Before You Start Any Task

1. Read `PLAN.md` and the specific task file under `tasks/` assigned to you.
2. Inspect the existing workspace structure before creating or modifying files.
3. Confirm you are working on a dedicated feature branch (never commit directly to `main`).
4. Do **not** expand scope beyond the active task file. If you discover a prerequisite issue or future improvement, note it in your summary instead of refactoring unrelated code.

---

## 2. Architecture & Code Quality Rules

### Strict Crate Boundaries
* `albatross-core` MUST remain pure Rust with **zero** OS-specific (`windows-sys`, `zbus`, `x11rb`) or UI (`slint`, `tray-icon`) dependencies.
* `albatross-platform` implements OS traits defined in `albatross-platform/src/lib.rs`. All `unsafe` blocks belong strictly inside platform modules, must be as small as possible, and require a `// SAFETY:` comment explaining why the invariant holds.
* `albatross-app` coordinates the daemon, tray, CLI, and Slint UI. It must not contain business logic for refresh-rate decisions or hysteresis.

### Power & Performance Discipline
* **Zero polling:** Never spawn a loop that sleeps and checks battery/AC status repeatedly. Always use OS notifications or D-Bus signals.
* **Zero idle UI:** The Slint window must be instantiated on demand and dropped on close. Do not keep a hidden rendered window alive in memory.
* **Atomic config writes:** Write config to a temp file in the same directory and rename it into place so crashes never corrupt user settings.

### Rust Standards
* Format all code with `cargo fmt`.
* Ensure `cargo clippy --all-targets -- -D warnings` passes with zero warnings (gate OS-specific crates properly with `#[cfg(target_os = "...")]`).
* Avoid `.unwrap()` and `.expect()` in library or daemon code. Use `thiserror` for structured errors in `core`/`platform` and `anyhow` in `app`.
* Keep functions small, readable, and single-purpose. Prefer explicit enums and newtypes over bare booleans or magic integers (e.g., `RefreshRateHz(u32)` rather than raw `u32`).
* Every change to `albatross-core` must include deterministic unit tests covering edge cases.

---

## 3. Git Branch Naming Conventions

Use lowercase, hyphen-separated branch names that include the type, task number, and short description:

```text
<type>/task-<NN>-<short-kebab-description>
```

**Allowed `<type>` prefixes:**
* `feat/` — New functionality (e.g., `feat/task-01-core-rules`)
* `fix/` — Bug fixes (e.g., `fix/task-03-wake-reconcile`)
* `ui/` — UI/Slint layout and theming work (e.g., `ui/task-06-settings-window`)
* `refactor/` — Code restructuring without behavior changes
* `docs/` — Documentation updates
* `chore/` — Tooling, CI, dependencies, packaging

---

## 4. Git Commit Message Standards

Follow **Conventional Commits** and **always include the task ID** in the scope so progress can be tracked cleanly in `git log`:

```text
<type>(task-<NN>): <imperative summary in lowercase>

[optional brief body explaining why, not what]
```

**Examples:**
* `feat(task-01): implement refresh-rate decision engine with hysteresis`
* `test(task-01): add boundary tests for 79/80/82 percent threshold`
* `feat(task-03): add win32 power setting notification message window`
* `ui(task-06): implement slate-teal dark and light theme tokens in slint`
* `docs(task-07): add linux packaging instructions to readme`

**Commit Hygiene:**
* Keep commits atomic—one logical change per commit.
* Run `cargo fmt --check`, `cargo clippy`, and `cargo test` before committing.
* Never commit build artifacts, local IDE caches, or unrequested lockfile churn.

---

## 5. Verification Checklist (Include in Final Response)

When completing a task, summarize:
1. Files created or modified.
2. Exact test/lint commands executed and their results.
3. Any platform-specific code that could not be compiled/tested on the current host OS.
4. Any follow-up items discovered outside the task scope.