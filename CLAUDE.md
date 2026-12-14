# Together — agent context

> **⚠ Пересмотр (2026-12-13):** пользователь решил делать окно управления тоже на нативном Rust ради низкого потребления RAM и маленького exe. Tauri/WebView2/React/TypeScript/shadcn/ts-rs НЕ скаффолдить. UI-тулкит выбирается спайком S-02 (кандидаты: Slint, egui, iced). Палитра и визуальный стиль на пересмотре (задача D-03: светлая тема по референсу 1, тёмная по референсу 2 — розовый пиксель-арт). Ниже устаревшие пункты про Tauri/React/графит действуют только до закрытия S-02/D-03; ADR-0002 и ADR-0005 будут переведены в Superseded.

## Goal
Windows 11 app "Together" ("Just the two of us."): pick an existing window (Discord, Telegram, browser call), select >=2 regions, show each as a live borderless always-on-top card (shapes, frames, click-through) over a movie.
Local-only, no account, no own server, no telemetry (Overlay product, MVP). Together Rooms is an optional post-MVP extension (ADR-0003).
Non-goals: see PRODUCT.md ("Не цели"). Docs are in Russian; API/tech names in English.

## Tech decisions
- Tauri 2.13: main UI window only (settings, studio, tray). Not used for rendering cards.
- Overlay: native Win32 thread with its own message loop, MTA, D3D11 + DirectComposition; one top-level window per card.
- Capture: WGC proposed per ADR-0001, pending spike S-01 (DWM Thumbnail = fallback). Do not treat as final before S-01.
- `windows` crate pinned 0.62 (matches tauri 2.13 / wry 0.58.2); check `cargo tree -d`.
- Contracts Rust <-> TS via ts-rs (ADR-0005); generated types are never hand-edited.
- Frontend: React + TypeScript + Vite + Tailwind + shadcn (adapted to our tokens) + motion + Zustand + Lucide + Inter.
- i18n: ru default, en second.

## Planned structure (planned — update when created)
```
src/                    React UI
src-tauri/src/{capture,compositor,overlay,windows,commands,shortcuts,settings,diagnostics}
crates/                 shared Rust crates (core)
spikes/                 throwaway experiments (S-01 ...)
assets/brand            logo, tray icons (exists)
docs/adr, docs/research (exist)
```

## Commands (fill in once scaffolded)
- Rust: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` — TODO confirm paths
- Frontend: `pnpm typecheck`, `pnpm lint`, `pnpm test` — TODO
- Build: `pnpm tauri build` — TODO
- Cyrillic project path: if NSIS/makensis fails, build from an ASCII path (copy/junction) or in CI.

## Dev rules
- No video frames over IPC/JSON/Base64. Frames stay on GPU/native side.
- One capture session per source; many cards share it.
- Pause capture/render for hidden previews and hidden cards. No polling; use events.
- Minimal dependencies; justify each new one.
- Least-privilege Tauri capabilities; no broad fs/shell/http scopes.
- Privacy: no frames written to disk by default; capture only the window the user explicitly chose, after an explicit action; no injection into other processes; no private Discord APIs/tokens; no DRM/protected-content bypass; no telemetry.
- Click-through must always have a working hotkey exit.
- Never claim something is tested/working without running it; say "not verified" otherwise.

## Delegation rules
Every task handed to an agent states: Task ID, owner (from `.claude/agents`), allowed files, acceptance criteria, verification commands.
- Two agents never edit the same files.
- Parallel code tasks run in separate git worktrees.
- Shared manifests (Cargo.toml, package.json, tauri.conf.json, capabilities) and contracts (ts-rs types) are edited only by the assigned owner.
- Reports include evidence (command output, measurements, file paths), not just conclusions.
- Owner names in TASKS.md: product-research-architect, windows-rust-engineer, graphics-performance-engineer, product-designer, frontend-motion-engineer, rtc-integration-researcher, qa-security-engineer, build-release-engineer, team-lead, user.

## Design principles
- Use palette tokens only (see assets/brand/README.md, DESIGN_SYSTEM.md when created); no hardcoded colors.
- Compact density; Discord-grade quality, inspired not copied.
- No neon, no glassmorphism, no oversized headings.
- Motion under 300 ms; respect `prefers-reduced-motion`.

## Quality gates
Definition of Done: PRODUCT.md (17 items). Before "done": fmt/clippy/typecheck/lint/tests pass, performance measured, evidence attached.

## Links
- [PRODUCT.md](PRODUCT.md), [ROADMAP.md](ROADMAP.md), [TASKS.md](TASKS.md)
- [docs/adr](docs/adr/README.md), [docs/research](docs/research)
- [assets/brand/README.md](assets/brand/README.md)
- To be created: ARCHITECTURE.md, DESIGN_SYSTEM.md, PERFORMANCE.md, TEST_PLAN.md, SECURITY.md, KNOWN_ISSUES.md, CHANGELOG.md
