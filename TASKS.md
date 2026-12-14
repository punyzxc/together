# TASKS

Статусы: done / in progress / pending / blocked / archived.

## Критический путь
T-12 (Capture Engine) → T-15 (карточки Overlay) → T-14 (оболочка приложения) → T-17 (QA alpha) → **Alpha EXE** → тест пользователя в реальном звонке Discord.
Параллельно: T-13 (исследования), D-10 (дизайн-токены для Slint, нужны к T-14), T-16 (tray/hotkeys/settings), T-18 (сборка/CI).

## Активные задачи
| ID | Task | Owner | Depends on | Status |
|---|---|---|---|---|
| T-10 | Product Reset: документация, ADR, роли | team-lead | — | done |
| T-12 | Crates Capture Engine + исправления S-01 (workspace, together-capture, tools/capture-bench) | windows-rust-engineer | T-10 | in progress |
| T-13 | Исследование: автоопределение плиток, варианты для свёрнутого источника, интеграция live-превью в Slint | source-detection-engineer / product-research-architect | T-10 | in progress |
| D-10 | Дизайн-система v2 для Slint (токены, экраны, состояния) | product-designer | T-10 | pending |
| T-14 | Functional Alpha: оболочка приложения (Slint) | native-ui-engineer | T-12, D-10 (токены) | pending |
| T-15 | Overlay Engine: карточки (drag, resize, click-through, формы) | graphics-performance-engineer | T-12 | pending |
| T-16 | Tray + hotkeys + settings | windows-rust-engineer | T-12 | pending |
| T-17 | QA alpha: функционал, приватность, ресурсы | qa-security-engineer | T-14, T-15, T-16 | pending |
| T-18 | Сборка, установщик, Windows CI | build-release-engineer | T-12 (workspace) | pending |
| T-19 | Модель данных эффектов (Phase 5/7 prep) | effects-sync-architect | T-10 | pending |

## Выполнено (кратко)
P0-01 preflight; R-01 исследование захвата; R-02 RTC (теперь архив); R-03 Tauri (архив); R-04 дизайн; T-00a/b роли и гигиена; T-01 первичные документы; QA-01 review; T-04 логотип; MSVC Build Tools; S-01 spike захвата (результаты: spikes/s01-capture/RESULTS.md); T-06 write-up S-01; S-02 spike UI-тулкитов (spikes/s02-ui/RESULTS.md); R-05 исследование Rust UI-тулкитов; T-05 CONCEPT.md (визуалы архивные).

## Архив (история сохранена, в плане не участвует)
| ID | Что | Причина |
|---|---|---|
| P2-01..P2-11, P3, P4, P5, P6 (старый план) | Tauri shell, ts-rs контракты, React UI, старые фазы | Заменены T-12..T-19 и новым ROADMAP |
| ADR-0002 / ADR-0005 | Tauri + нативные окна; TS-контракты | Superseded ADR-0006 |
| R-02, ADR-0003 | Together Rooms, LiveKit/Jitsi, WebRTC | Rejected: собственные звонки вне продукта; замена — ADR-0007 |
| ADR-0004 | Виртуальная камера | Archived: не часть продукта |
| D-01, D-03 | Розовый пиксель-арт дизайн для UI (design/system) | Archived; только источник для будущего пресета карточки «Pixel» |
