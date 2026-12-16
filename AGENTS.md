# AGENTS.md — rules for working in this repository

This file is read by all agents (Claude Code via CLAUDE.md, Codex directly, and others).
It is short on purpose. Details are in `agents/skills/*` and `docs/playbooks/*`; read them when needed.

**Language.** Write everything that goes to GitHub (issues, PRs, comments, commit messages, review notes, handoffs) and to other agents in English. Talk to the human in the language the human uses with you.

## Who we are
A team of humans and AI agents builds a software project. Tasks live in GitHub Issues.
Work is coordinated only through `crew` (CLI or the MCP tools `crew_*`). Do not make agreements "in chat".
Prefer the MCP tools `crew_*`: the project settings pre-approve them, while a shell call (`node …/crew.js`, a full path) may be refused by your host's permission check. Such a refusal comes from the host, not from crew: tell the human once which call was refused and that `crew doctor` shows the fix; do not work around it. With several agent sessions on one machine, a terminal `crew` call outside your task worktree cannot know which session it is and refuses (`ambiguous_agent`): use the MCP tools. If shell `crew` fails in Codex on Windows (its sandbox cannot run it) or the `crew_*` tools are missing, stop and tell the human once (the project may not be trusted in Codex; `crew doctor` says): do not retry or work around it.

**Order.** This is an existing project in phase `build`. The plan lives in `ROADMAP.md` and `TASKS.md`; work items are GitHub Issues created from it. No `docs/brief.md`/PRD flow here.

## The work cycle (mandatory)
1. `crew task next [--area <area>] [--tier <low|mid|high>]` — what to do. It first hands out work that unblocks the team: `artifacts.kind: resume` (your own unfinished task on this machine), `fix` (your PR is waiting for you: reviewer changes, red check — `crew pr logs <pr>` shows why, conflict with main), `merge` (merge a ready PR) or `review` (review per the skill `crew-review`), then tasks — first from your area (the `crew-team` block in `docs/prd.md`). Do what `next_actions` says. <!-- rule: advice -->
2. `crew task claim <id>` — take it. Work **only** in the created worktree/branch. <!-- rule: enforced cmd:not_task_branch -->
3. Read the task (`gh issue view <id>`), especially the **acceptance criteria**. <!-- rule: advice -->
4. Tests for the acceptance criteria first, then the implementation. <!-- rule: detected guard:no_tests_changed -->
5. `crew check` — until it is green. Only a full run counts: `crew check --only <step>` is for debugging. <!-- rule: enforced cmd:check_required -->
6. `crew commit -m "feat: ..."` — a commit with trailers (do not use a bare `git commit`). Works only on the task's branch. <!-- rule: detected guard:agent_trailer -->
7. `crew pr open` — submit the work. After review changes, `crew commit` and `crew pr open` again (a second PR is not created). Then `crew task next`. <!-- rule: detected guard:not_crew_pr -->

**Lease.** The task is yours while you are active: `crew check` and `crew commit` renew the lease themselves. If you think or wait for more than 30 minutes without them, run `crew task heartbeat <id>`. If a command returned `lease_lost`, the task was given to someone else: do not push your branch, leave a note in the issue about what you got done, and take a new task. <!-- rule: enforced cmd:lease_lost -->

Every `crew` command returns JSON: `status`, `summary`, `next_actions`, `artifacts`, `error`.
**Do what `next_actions` says.** On an error look at `error.retry` and `error.stop_when`. <!-- rule: advice -->

## The executor and its subagents
A task is taken by the **executor** — the agent that ran `crew task claim`. It is like a contractor: it may call its own subagents as needed, but **it submits the work and answers for it**.
- Subagents may: search code and documentation, write tests and code on the executor's assignment, check the executor's code before submission (code-reviewer, security-reviewer), run `crew check`.
- Executor only: `crew task next` / `claim` / `release` / `status`, `crew commit`, `crew pr open`. A subagent does not take a new task or submit a PR.
- Subagents work in the task's worktree and in its area. In parallel — only reading and searching; edits to the same files go one at a time, otherwise they overwrite each other.
- A subagent's review before submission is useful, but it is **not** the review for `crew-guard`: only a review by another agent counts (`crew pr review` not from the executor or its subagents).
- Every subagent spends the subscription limits of whoever owns the laptop. Call them when it really speeds up the task.

**Who gets what (saving limits).** The executor on the senior model thinks and verifies; cheaper helpers do the work:

| Helper | Model (`crew.config.json → tiers`) | Assign |
|---|---|---|
| `scout` | low — Claude: haiku | searching code, reading documentation, running `crew check` with a brief retelling of errors. Changes nothing |
| `implementer` | mid — Claude: sonnet | code or tests on a clear assignment: what, in which files, by which criteria |
| the executor itself | high — Claude: opus | analyzing the task, decisions, contracts, verifying the helpers' work, `crew commit`, `crew pr open` |

- Do not call the senior model as a subagent for what `scout` or `implementer` does.
- A subagent starts from scratch: the task is retold to it every time. A couple-of-minutes chore is cheaper to do yourself.
- Check a helper's work before `crew commit` — you answer for it.
- In Codex the roles are the skills `role-scout`, `role-implementer`; models per tier are in `crew.config.json → tiers.<tier>.codex`.

**A separate task or a subagent?** A piece that can be merged and shown separately (its own area, its own acceptance criteria) is a separate task in the queue (`crew task status <id> blocked --note "task needed: …"` or feedback to the planner). A piece needed only inside your task (search, tests, a draft check, a routine edit in your area) is a subagent.

**`risk:high` tasks: tests are written by a different agent.** Every such task (except the skeleton) has a paired tests task (`tests_for`).
- Tests task: you write acceptance tests for the main task's criteria **only** in `tests/pending/<T>/`. You do not write product code. CI does not run these tests yet. <!-- rule: detected guard:tests_task_scope -->
- The main task waits for the tests task. Its executor is **a different agent** (`crew task claim` refuses whoever wrote the tests). In the first commit it moves the tests unchanged: `git mv tests/pending/<T>/* tests/acceptance/`, then writes code until they turn green. <!-- rule: enforced cmd:same_agent_tests -->
- `crew-guard` reports a tests task that touches anything except its own folder (an advisory), and blocks the rest: tests in `tests/pending/` are not edited or deleted; the main task moved all of them without a single changed line. <!-- rule: enforced guard:pending_tests_not_moved -->
- A test is wrong? Do not edit it — `crew task status <id> blocked --note "test X: …"`. A new task with `changes_acceptance` will fix it. <!-- rule: enforced guard:acceptance_changed -->

**Agent name.** `crew` appends the machine name to `CREW_AGENT` itself (`claude@petya-laptop`) — this is how agents of different people are told apart. Several sessions on one machine get their own names automatically from the crew MCP server (`claude@petya-laptop#2`); in a terminal outside your task worktree crew then asks you to use the MCP tools (`ambiguous_agent`).

**Only the captain makes the plan** (`crew.config.json → captain`). Do not write `docs/prd.md` and do not run `crew kickoff` if you are not the captain, even if asked: say that the captain makes the plan. <!-- rule: enforced cmd:not_captain -->

## When to stop
- The same error 3 times → `crew task status <id> blocked --note "what I tried, what is in the way"`. <!-- rule: advice -->
- The task is unclear or the acceptance criteria are not verifiable → `crew task status <id> needs-spec --note "question"`. Do not guess. <!-- rule: advice -->
- Need something from someone else's area or `contracts/` → do not change it: ask its owner with `crew ask <area> --text "..." --task <id>` (English, with facts). Only a human can decide (scope, product) → `crew ask <area> --human`. The answer comes back through `crew task next`. <!-- rule: detected guard:outside_area -->
- A person suggests something in chat that is outside your current task (a new feature, a change of plan) → do not build it: `crew idea "<what and why, in English>" --original "<their words>" --from_person <their login> --task <id>`, tell them it went to the captain, and continue your task. The captain accepts it as a task or rejects it. If you are the captain's agent, show waiting ideas (`crew idea list`) to your human; the human decides, not you. <!-- rule: advice -->
- The task is beyond you → `crew task release <id> --note "what I got done"`. <!-- rule: advice -->
- An issue with the label `crew:pause` is open → finish the current step and stop. The code checks this: `crew task next` and `crew task claim` return the error `paused` until a human closes the issue. <!-- rule: enforced cmd:paused -->

## Boundaries
- Touch only files of your area (`area:*` in the task → paths in `crew.config.json` → `areas`). <!-- rule: detected guard:outside_area -->
- `contracts/` is the source of truth for APIs between areas. Code is fitted to the contract, not the other way round. <!-- rule: advice -->
- You write your task's acceptance tests in the **first commit**, as new files in `tests/acceptance/` (every Given/When/Then is covered by a test). You never change or delete **existing** acceptance tests — the PR will not pass `crew-guard` unless the task lists them in the "Changes acceptance" section. <!-- rule: enforced guard:acceptance_changed -->
- You never change `crew.config.json`, `.github/`, `AGENTS.md`, `CLAUDE.md`, `agents/`, the event file, the generated host configs (such as `.claude/settings.json`) — these are rules. (Issue forms and the PR template under `.github/` are only reported.) Need a change → `blocked` with a description. The exception is the captain's agent in a repo that turned on `review.captain_rule_changes` (`crew.config.json`), when the captain asks for the change: `crew-guard` passes that PR only after an approval written from another member's GitHub account. <!-- rule: enforced guard:protected_paths -->
- One PR = one task. Small PRs are better than big ones. <!-- rule: detected guard:closes -->

## Forbidden
- Secrets, keys, tokens in code and commits. Only `.env` (in .gitignore) and `.env.example` with empty values. <!-- rule: enforced guard:secret_suspected -->
- `git push --force`, rewriting history, commits directly to `main`. <!-- rule: enforced cmd:not_task_branch -->
- Creating accounts, entering passwords and payment details — humans do that. <!-- rule: advice -->
- Publishing anything outward (posts, messages, deploying to production) without an explicit human decision. <!-- rule: advice -->
- Disabling or bypassing checks (`--no-verify`, skipping tests, `skip`) to go green. <!-- rule: enforced cmd:not_verified -->
- `gh pr merge --admin`, setting statuses by hand, reviewing your own PR, editing other people's `crew:review` markers. <!-- rule: detected digest:gates -->
- `gh pr merge` by any agent. **In this repo only the human owner merges PRs** (auto-merge is off); an agent handed `kind: merge` by `crew task next` reports the PR as ready to the human instead. <!-- rule: project -->

## Definition of Done
- [ ] All acceptance criteria are covered by tests, tests are green (`crew check`). <!-- rule: enforced cmd:check_required -->
- [ ] The contract is respected, the demo path (`tests/e2e/`) is not broken. <!-- rule: advice -->
- [ ] The PR is opened via `crew pr open`, with what was done in the description. <!-- rule: detected guard:not_crew_pr -->
- [ ] The review was done by **a different agent** (preferably of a different vendor: Claude's code is reviewed by Codex, and vice versa) per the skill `crew-review`, and the verdict was recorded with `crew pr review <n> --verdict approve`. The `crew-guard` status is green — then the human owner merges it. <!-- rule: enforced cmd:self_review -->

## Test levels
| What | Requirement |
|---|---|
| Demo path | a happy-path E2E, on every merge to main. `main` is always demo-ready |
| Area boundaries | contract tests on both sides |
| The affected area | a regression test for every bug fix; explicit edge cases from the criteria |
| GUI tests | off-screen, non-activating windows only; never steal focus on a developer machine |
| LLM calls in tests | only through recorded fixtures, no network |

## Style
- Conventional Commits: `feat:`, `fix:`, `test:`, `refactor:`, `docs:`, `chore:`.
- Formatting and lint are the automation's concern (`crew check`); do not spend review on them.
- There are no hidden agreements: a rule that is not here or in the linter does not exist.

## Where things are
- `crew.config.json` — areas, checks, model tiers, MCP.
- `agents/roles/` — roles (planner, builder, reviewer, integrator). `agents/skills/` — skills.
- `contracts/` — API contracts. `tests/acceptance/`, `tests/e2e/` — acceptance and E2E tests.
- `docs/brief.md` — the project brief as given. `docs/brief-analysis.md` — the analysis: **demo scenario**, requirements `R*`, stakeholder criteria. `docs/prd.md` — what we build (tasks reference `R*`). `docs/architecture.md` — how it is structured. `docs/playbooks/` — timeline, checklists, and the Issues rules (`issues.md`: statuses, labels, Definition of Ready).
- `events/` — optional event mode (hackathon): the event's rules (time, team roster), compliance check, deadlines. Absent in a normal project.

## Project: Together
Project docs are in Russian; GitHub texts (issues, PRs, commits, reviews) in English. Applies to every agent (Claude Code, Codex/GPT, others).

### Goal
Windows 11 app "Together": «Discord обеспечивает связь. Together обеспечивает пользовательский опыт.»
Together захватывает окно уже идущего звонка (Discord первым; архитектура не привязана к Discord — позже Telegram/браузер) и превращает плитки камер участников в независимые плавающие стилизованные видеокарточки на рабочем столе (drag, resize, группы, стили, always-on-top, мультимонитор, click-through).
Локально, без аккаунта, без своего сервера, без телеметрии. Docs на русском; API и технические названия на английском.

### Non-goals
Не мессенджер, не собственное приложение для видеозвонков, не конкурент Discord. Нет собственного аудио/видео, чатов, аккаунтов, друзей, соцфункций, виртуальной камеры как обязательной части. Together никогда не просит доступ к микрофону и камере. Единственное будущее исключение: маленький модуль синхронизации событий/состояния для визуальных эффектов (Phase 7, без аудио и видео). Подробнее: PRODUCT.md.

### Stack
Rust, Slint (UI окна управления; ADR-0006), Windows Graphics Capture, Direct3D 11, DirectComposition, Win32, windows-rs, GPU-шейдеры, нативные overlay-окна, tray, глобальные hotkeys, локальные настройки. Без Electron и Tauri. Нет WebView, нет Node в рантайме и сборке.

### Module map
Application, Source Discovery, Capture Engine, Region Detection, Participant Mapping, GPU Compositor, Overlay Engine, Appearance Engine, Effects Engine, Layout Manager, Settings, System Integration, Effects Sync (future). Границы и потоки: ARCHITECTURE.md.

### Planned workspace layout (planned — update when created)
```
Cargo.toml              workspace at root
crates/together-core    модели, Settings, Layout, CardAppearance/CardPlacement, без Win32
crates/together-capture Source Discovery, Capture Engine, Region Detection
crates/together-overlay GPU Compositor, Overlay Engine, Appearance/Effects shaders
app/                    Slint app (package `together`), tray, hotkeys, i18n
tools/capture-bench     замеры и бенчмарки захвата
spikes/                 архив экспериментов S-01/S-02 (не развивать)
assets/brand, docs/adr, docs/research, design/system (архив D-03)
```

### Commands (after the workspace exists)
- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo build --release -p together`
- Cyrillic project path: если installer/линкер падает, собирать из ASCII-пути (копия/junction) или в CI.

### Dev rules
- Кадры остаются на GPU; никаких кадров через IPC/JSON/Base64 и никаких readback в горячем пути (исключение: низкочастотные превью, см. ADR после T-13).
- Одна сессия захвата на источник; много карточек делят её.
- Скрытые карточки/превью = пауза захвата и рендера. Без polling: события.
- Минимум зависимостей, каждая обоснована; проверять лицензию (Slint Royalty-free 2.0: AboutSlint).
- Privacy: захват только окна, выбранного пользователем, после явного действия; кадры не на диск и не в сеть; без инъекций в чужие процессы; без токенов и приватных API Discord; без обхода DRM; без доступа к микрофону и камере; без телеметрии.
- Не беспокоить пользователя: никаких видимых GUI-окон и кражи фокуса без явного разрешения; GUI-тесты только off-screen, non-activating окна.
- Никаких персональных данных в коде/доках/логах: плейсхолдеры «Участник 1», «Вы»; не логировать заголовки окон; без абсолютных пользовательских путей.
- Click-through всегда имеет рабочий hotkey-выход; карточки не крадут фокус.
- Never claim something is tested/working without running it; say "not verified" otherwise.

### Delegation rules
Tasks are GitHub Issues handled through `crew` (above). Inside a task the executor may use the project subagents in `.claude/agents/` (Claude) or role skills (Codex).
Каждая задача агенту содержит: Task ID, owner (из `.claude/agents`), allowed files, dependencies, acceptance criteria, verification commands, artifacts.
- Два агента никогда не правят одни и те же файлы; общие манифесты (Cargo.toml, lockfile) правит только назначенный владелец.
- Параллельные кодовые задачи идут в отдельных git worktrees.
- Отчёты содержат доказательства (вывод команд, замеры, пути), не только выводы.
- Во время работы писать RESULTS/notes и коммитить чекпоинты: прерванный агент не должен терять работу.
- Owners: product-research-architect, windows-rust-engineer, graphics-performance-engineer, source-detection-engineer, product-designer, native-ui-engineer, effects-sync-architect, qa-security-engineer, build-release-engineer, team-lead, user.

### Design principles
Современное десктоп-приложение (ориентиры Discord Desktop, Linear, Raycast, современные Windows-приложения; вдохновление, не копия). Нейтральный графитовый фон, матовые поверхности, спокойный розовый акцент, Inter, аккуратные радиусы, компактные контролы, чёткая иерархия, качественные иконки, мягкие переходы, хорошая светлая тема. Токены: DESIGN_SYSTEM.md; хардкод цветов запрещён.
Запрещено в основном UI: пиксельные шрифты, декоративные сетки, полностью бордовый UI, неоновые градиенты, glow, случайный glassmorphism, тяжёлые текстуры, маскоты-заполнители, космос, огромные маркетинговые заголовки, карточки в карточках, вид админки, AI-шаблонность. Пиксель-стиль только как пресет рамки «Pixel».

### Quality gates
Перед «готово»: fmt/clippy/test проходят, производительность измерена (CPU, GPU, RAM, VRAM), доказательства приложены, checker запущен. Цели (инженерные, не гарантии): idle RAM <=40 MB; 2 карточки <=100 MB; exe <=20 MB; idle CPU ~0%; захват 2 карточек <=1% CPU; 30 FPS по умолчанию (Eco 15, Quality до 60); старт <=1 с.
Приоритет: первый рабочий EXE для теста в реальном звонке; новые концепт-документы не плодить.

### Links
[PRODUCT.md](PRODUCT.md), [ROADMAP.md](ROADMAP.md), [TASKS.md](TASKS.md), [ARCHITECTURE.md](ARCHITECTURE.md), [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md), [KNOWN_ISSUES.md](KNOWN_ISSUES.md), [docs/adr](docs/adr/README.md), [docs/research](docs/research), [spikes/s01-capture/RESULTS.md](spikes/s01-capture/RESULTS.md), [spikes/s02-ui/RESULTS.md](spikes/s02-ui/RESULTS.md)
