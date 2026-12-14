# Together — agent context

## Goal
Windows 11 app "Together": «Discord обеспечивает связь. Together обеспечивает пользовательский опыт.»
Together захватывает окно уже идущего звонка (Discord первым; архитектура не привязана к Discord — позже Telegram/браузер) и превращает плитки камер участников в независимые плавающие стилизованные видеокарточки на рабочем столе (drag, resize, группы, стили, always-on-top, мультимонитор, click-through).
Локально, без аккаунта, без своего сервера, без телеметрии. Docs на русском; API и технические названия на английском.

## Non-goals
Не мессенджер, не собственное приложение для видеозвонков, не конкурент Discord. Нет собственного аудио/видео, чатов, аккаунтов, друзей, соцфункций, виртуальной камеры как обязательной части. Together никогда не просит доступ к микрофону и камере. Единственное будущее исключение: маленький модуль синхронизации событий/состояния для визуальных эффектов (Phase 7, без аудио и видео). Подробнее: PRODUCT.md.

## Stack
Rust, Slint (UI окна управления; ADR-0006), Windows Graphics Capture, Direct3D 11, DirectComposition, Win32, windows-rs, GPU-шейдеры, нативные overlay-окна, tray, глобальные hotkeys, локальные настройки. Без Electron и Tauri. Нет WebView, нет Node в рантайме и сборке.

## Module map
Application, Source Discovery, Capture Engine, Region Detection, Participant Mapping, GPU Compositor, Overlay Engine, Appearance Engine, Effects Engine, Layout Manager, Settings, System Integration, Effects Sync (future). Границы и потоки: ARCHITECTURE.md.

## Planned workspace layout (planned — update when created)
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

## Commands (after the workspace exists)
- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo build --release -p together`
- Cyrillic project path: если installer/линкер падает, собирать из ASCII-пути (копия/junction) или в CI.

## Dev rules
- Кадры остаются на GPU; никаких кадров через IPC/JSON/Base64 и никаких readback в горячем пути (исключение: низкочастотные превью, см. ADR после T-13).
- Одна сессия захвата на источник; много карточек делят её.
- Скрытые карточки/превью = пауза захвата и рендера. Без polling: события.
- Минимум зависимостей, каждая обоснована; проверять лицензию (Slint Royalty-free 2.0: AboutSlint).
- Privacy: захват только окна, выбранного пользователем, после явного действия; кадры не на диск и не в сеть; без инъекций в чужие процессы; без токенов и приватных API Discord; без обхода DRM; без доступа к микрофону и камере; без телеметрии.
- Не беспокоить пользователя: никаких видимых GUI-окон и кражи фокуса без явного разрешения; GUI-тесты только off-screen, non-activating окна.
- Никаких персональных данных в коде/доках/логах: плейсхолдеры «Участник 1», «Вы»; не логировать заголовки окон; без абсолютных пользовательских путей.
- Click-through всегда имеет рабочий hotkey-выход; карточки не крадут фокус.
- Never claim something is tested/working without running it; say "not verified" otherwise.

## Delegation rules
Каждая задача агенту содержит: Task ID, owner (из `.claude/agents`), allowed files, dependencies, acceptance criteria, verification commands, artifacts.
- Два агента никогда не правят одни и те же файлы; общие манифесты (Cargo.toml, lockfile) правит только назначенный владелец.
- Параллельные кодовые задачи идут в отдельных git worktrees.
- Отчёты содержат доказательства (вывод команд, замеры, пути), не только выводы.
- Во время работы писать RESULTS/notes и коммитить чекпоинты: прерванный агент не должен терять работу.
- Owners: product-research-architect, windows-rust-engineer, graphics-performance-engineer, source-detection-engineer, product-designer, native-ui-engineer, effects-sync-architect, qa-security-engineer, build-release-engineer, team-lead, user.

## Design principles
Современное десктоп-приложение (ориентиры Discord Desktop, Linear, Raycast, современные Windows-приложения; вдохновление, не копия). Нейтральный графитовый фон, матовые поверхности, спокойный розовый акцент, Inter, аккуратные радиусы, компактные контролы, чёткая иерархия, качественные иконки, мягкие переходы, хорошая светлая тема. Токены: DESIGN_SYSTEM.md; хардкод цветов запрещён.
Запрещено в основном UI: пиксельные шрифты, декоративные сетки, полностью бордовый UI, неоновые градиенты, glow, случайный glassmorphism, тяжёлые текстуры, маскоты-заполнители, космос, огромные маркетинговые заголовки, карточки в карточках, вид админки, AI-шаблонность. Пиксель-стиль только как пресет рамки «Pixel».

## Quality gates
Перед «готово»: fmt/clippy/test проходят, производительность измерена (CPU, GPU, RAM, VRAM), доказательства приложены, checker запущен. Цели (инженерные, не гарантии): idle RAM <=40 MB; 2 карточки <=100 MB; exe <=20 MB; idle CPU ~0%; захват 2 карточек <=1% CPU; 30 FPS по умолчанию (Eco 15, Quality до 60); старт <=1 с.
Приоритет: первый рабочий EXE для теста в реальном звонке; новые концепт-документы не плодить.

## Links
[PRODUCT.md](PRODUCT.md), [ROADMAP.md](ROADMAP.md), [TASKS.md](TASKS.md), [ARCHITECTURE.md](ARCHITECTURE.md), [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md), [KNOWN_ISSUES.md](KNOWN_ISSUES.md), [docs/adr](docs/adr/README.md), [docs/research](docs/research), [spikes/s01-capture/RESULTS.md](spikes/s01-capture/RESULTS.md), [spikes/s02-ui/RESULTS.md](spikes/s02-ui/RESULTS.md)
