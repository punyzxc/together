# Architecture Decision Records

| ADR | Тема | Статус |
|---|---|---|
| [0001](0001-capture-and-overlay-pipeline.md) | Пайплайн захвата и оверлея | Proposed (ждёт T-12) |
| [0002](0002-app-shell-hybrid-tauri-native.md) | Оболочка: Tauri + нативные окна | Superseded by 0006 |
| [0003](0003-rooms-rtc-strategy.md) | RTC для Rooms | Rejected / Archived |
| [0004](0004-virtual-camera.md) | Виртуальная камера | Superseded by 0009 |
| [0005](0005-ts-contracts.md) | TS-контракты (ts-rs) | Superseded |
| [0006](0006-native-rust-ui-slint.md) | Нативный Rust UI на Slint | Accepted |
| [0007](0007-effects-sync-events-only.md) | Синхронизация эффектов: только события | Proposed (future) |
| [0008](0008-face-rig-masks-characters.md) | Лицо, маски и 3D-персонажи | Accepted для масок, персонажи отложены |
| [0009](0009-direct-cameras.md) | Камеры напрямую: своя камера, камера «Together», прямая связь | Accepted |

## Шаблон

```md
# ADR-NNNN: Название

- Статус: Proposed | Accepted | Deferred | Archived | Superseded | Rejected
- Источники: ссылки на docs/research

## Контекст
## Варианты
## Решение
## Последствия
## Проверка (эксперименты / метрики)
```
