# ROADMAP

## Phase 0 — Preflight [DONE]
- Цель: окружение и исследования.
- Результат: R-00..R-04, проверка формата агентов, роли и гигиена репозитория.
- Выход: окружение описано (docs/research/R-00), исследования готовы.

## Phase 1 — Architecture & spikes [IN PROGRESS]
- Цель: подтвердить пайплайн захвата.
- Результат: PRODUCT/ROADMAP/TASKS, ADR-0001..0005, spike S-01, затем architecture/perf/test/security docs (T-02), логотип (T-04).
- Выход: ADR-0001 Accepted по результатам S-01. Блокер: установка MSVC Build Tools.

## Phase 2 — Functional core
- Цель: работающий захват и оверлей без UI.
- Результат: core crate, перечисление окон, WGC capture service, модель регионов, overlay window manager, рендер карточки с формами, hotkeys, persistence настроек, tray, Tauri shell + commands, ts-rs контракты.
- Выход: ≥2 живые карточки с move/resize/pin/click-through и recovery hotkey.

## Phase 3 — Product UI
- Цель: интерфейс уровня Discord.
- Результат: выбор окна, выделение регионов, список карточек, настройки, tray-меню; шрифт Inter, иконки Lucide, motion по R-04.
- Выход: сценарий из PRODUCT.md проходится без документации.

## Phase 4 — Appearance & layouts
- Цель: Appearance studio и раскладки.
- Результат: формы, рамки, фильтры, 8 пресетов, сохранение/загрузка раскладок.
- Выход: все пресеты работают; раскладка восстанавливается.

## Phase 5 — Optimization & QA
- Цель: измеренная производительность и надёжность.
- Результат: замеры CPU/GPU/RAM, тесты, утечки, перечень untested (мультимонитор, DPI 125/150%, Discord).
- Выход: бюджет производительности выполнен; нет утечек ресурсов.

## Phase 6 — Release
- Цель: установщик и воспроизводимая сборка.
- Результат: NSIS-сборка (ASCII-путь или CI), иконки, документация.
- Выход: установка и запуск на чистой Windows 11.

## Phase 7 — Future extensions
- Цель: опциональные расширения.
- Результат: Together Rooms (ADR-0003), виртуальная камера (ADR-0004).
- Выход: начинается только после стабильного Overlay.
