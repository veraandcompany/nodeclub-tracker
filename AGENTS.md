# Repository Guidelines

## Project Structure & Modules
- `crates/nodeclub-core`: pure Rust logic — usage models, pi/OpenCode/Hermes readers, watchers, history, scan orchestration, formatting, logger, crash capture. No GPUI / no platform UI imports; `#![forbid(unsafe_code)]` except `core::crash` (scoped `#[allow(unsafe_code)]`).
- `crates/nodeclub-tracker`: the menu bar app — GPUI tray, popover dashboard, settings window. No scan/parse logic here; views call into `nodeclub_core`.
- pi data is **read-only**: session JSONL under `~/.pi/agent/sessions` (override `PI_SESSION_DIR`). Never write to `~/.pi`.
- Usage rollups are **inference-specific**: only turns served by NodeClub count. pi/OpenCode attribute by provider id (default `["nodeclub"]` = baseUrl `https://api.nodeclub.ai/v1`; override `PI_PROVIDERS`, comma-separated). Hermes has no provider id — its rows record the endpoint, so they are filtered on host `api.nodeclub.ai` (`endpoint` module, the single source of truth for the host). Sessions with no matching turns are skipped entirely (not listed as zero-usage projects).
- OpenCode usage comes from `~/.local/share/opencode/opencode.db` (**read-only** SQLite, bundled rusqlite; override `OPENCODE_DATA_DIR`). Schema drift degrades to an empty snapshot, never a crash. `UsageSnapshot` is source-agnostic; `UsageSnapshot::merged` folds pi + OpenCode + Hermes (projects sharing a path sum across sources). The snapshot also carries period rollups used by the UI: `by_model_by_day`, `by_hour`, `by_project_by_day` (+ the `by_model_for_period` / `by_project_for_period` helpers).
- Hermes usage comes from `~/.hermes/state.db` (**read-only** SQLite, WAL — designed for concurrent readers; override `HERMES_HOME`, profiles at `~/.hermes/profiles/<name>/state.db` are scanned too). Usage lives in `session_model_usage` route rows (per session/model/provider/base_url/task — the only exact split for sessions that switch providers mid-run), with a `sessions`-row fallback for pre-v20 schemas. Day attribution buckets session totals by `started_at` (Hermes' own convention — a session that runs past midnight lumps on its start day).
- Live-agent detection: pi is session-file mtime (`pi_watcher`) — working = touched within 2 min, idle within 30 min, covers herdr and bare-terminal pi alike, **not** provider-filtered (it's pi liveness); a long single tool call can briefly read as idle. Hermes is a `state.db` query (`hermes` watcher): live = `ended_at IS NULL`, fresh by MAX(heartbeat, latest message, start) — the `last_activity_at` heartbeat is ~60s rate-limited and must never be used alone; same 2 min/30 min windows. Deliberate asymmetry: Hermes agents are listed **only when their current route is NodeClub** (strict NodeClub-only tracker), pi agents are not.
- The app's own writable state lives in `~/.nodeclub-tracker/` (usage history JSON, override `PI_HISTORY_FILE`; settings JSON; logs). History is a backfill: the live session scan wins for days it covers. Settings: `~/.nodeclub-tracker/settings.json`, one-time imported from 0.5.0's UserDefaults on first run; cadences snap to the picker options (30 s – 5 h) on load.
- pi usage parsing lives in `nodeclub_core::pi_reader` as pure functions over JSONL lines; wire-format structs are private and map only the fields we need (assistant `usage` + `cwd` + entry `timestamp`).
- `crates/nodeclub-core/tests/*_tests.rs`: integration coverage for core behavior; mirror new core logic with focused tests. Environment overrides are **injected** (`&dyn Fn(&str) -> Option<OsString>` closures / explicit paths), never read globally — `std::env::set_var` is unsafe in edition 2024 and tests must never touch shared user state.
- `Scripts`: build/package helpers. `compile_and_run.sh` is the dev loop (kill, build, package, relaunch, verify). `package_app.sh` assembles `NodeClubTracker.app` from the Cargo product and stamps `Config/Info.plist` (a template) with the version/build; the build number is also compiled in (`NODECLUB_BUILD_NUMBER` → `build_info::build()`). `make_dmg.sh` builds the release DMG + SHA-256 sidecar (`make dist`). `make_gh_release.sh` is the one-shot release (`make release-gh`): preflight → DMG → tag → push → `gh release create`. Releases are ad-hoc signed only — no CI, no signing identity, built on this Mac; users remove the download quarantine with `xattr` (documented in README Install/Releases).
- `Config/Info.plist`: bundle metadata **template** (`__VERSION__`/`__BUILD__` placeholders stamped by `package_app.sh`). `LSUIElement` must stay `true` (menu-bar-only, no Dock icon).
- GPUI notes that bite: scrolling overflow requires a `Stateful` element (`.id(…)` upgrades a `Div`); tooltips draw inside the window at min-content size with no backdrop (the view paints it); an Accessory-policy app needs `App::activate(true)` to foreground windows; parameterized actions need a manual `gpui::Action` impl.

## Build, Test, Run
- Builds and tests need a Rust toolchain (edition 2024); no Xcode project. `cargo build --workspace`, `cargo test --workspace`.
- Dev loop: `make start` (builds debug, packages, relaunches, confirms the process stays up).
- Quick build: `cargo build`. Tests: `cargo test` (or `cargo test --test <name>`).
- Stop the app: `make stop`.
- Never run the raw `cargo run` binary as the app — the menu bar item and `LSUIElement` behavior only work through the packaged `.app`. (`cargo run -p nodeclub-tracker` is fine for log-level checks; `NODECLUB_AUTOOPEN_POPOVER=1` auto-opens the popover for smoke runs.)

## Coding Style & Naming
- 4-space indent, 120-char lines; `rustfmt`-compatible.
- `nodeclub-core` forbids `unsafe` outside `core::crash`; don't silence concurrency errors with `unsafe impl` — use the injected-path/injected-clock seams instead.
- Prefer modern APIs: GPUI entities + globals for app state; keep formatting logic pure (inject `now`/`offset`) so it is pin-testable.
- Degrade, don't fail: missing/corrupt files yield empty/default values, never panics or error propagation through the UI.
- Verbatim log-line formats match 0.5.0 (behavior R6) — never "improve" a log string.
- Favor small, typed structs/enums; organize files with `MARK:`/`// ---` sections.

## Testing Guidelines
- Tests live in `crates/nodeclub-core/tests/*_tests.rs`, named `feature_tests` with `test_*` methods.
- Never let tests touch shared user state (`~/.pi`, `~/.hermes`, `~/.nodeclub-tracker`); inject isolated paths (tempfile) and pinned times.
- Prefer core/model tests over UI tests. macOS UI automation is brittle; test state seams, not pixels. Golden-diff tooling (`examples/dump.rs` was removed at cut-over; the fixtures recipe in `examples/make_fixtures.rs` remains) covered the port; post-cut-over, behavior is verified by log side-by-side and reference screenshots in `notes/parity/`.
- Run `cargo test --workspace` before handoff.

## Versioning
- The single version source is the workspace `Cargo.toml`: `[workspace.package] version` + `[workspace.metadata.nodeclub] build`. `package_app.sh` stamps both into the bundle (`CFBundleShortVersionString`/`CFBundleVersion`) and compiles the build number into the binary (popover footer + launch log line show it).
- **Big changes** (new features, new UI surfaces like a settings window) bump the **minor** version: `0.5.0` → `0.6.0`.
- **All other changes** (fixes, tweaks, copy edits) bump the **patch** version: `0.6.0` → `0.6.1`.
- Also increment the `build` metadata (the build number) on every release so each release has a unique build.
- A release = commit the version bump, then `make release-gh` (see README Releases).

## Conventions
- Keep dependencies minimal; the GPUI stack pins are `=0.3.16` / `=0.3.0` per the migration plan — upgrade only after 0.6.0 ships, with confirmation.
- Commits: short imperative clauses (e.g. "Add task clear action", "Fix ticker leak"); keep commits scoped.