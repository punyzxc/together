# TASKS

Статусы: done / in progress / blocked / todo.

## Критический путь

MSVC install -> S-01 spike -> ADR-0001 final -> T-02 (architecture/perf/test/security docs) -> P2-01 core crate -> core capture + overlay (P2-02..P2-08) -> Tauri shell + contracts (P2-10, P2-11, P2-09) -> P3 product UI -> P4 appearance -> P5 QA -> P6 release.

## Таблица

| ID | Task | Owner agent | Depends on | Status |
|---|---|---|---|---|
| P0-01 | Preflight окружения | team-lead | — | done |
| R-01 | Исследование захвата | product-research-architect | P0-01 | done |
| R-02 | Исследование RTC/virtual camera | rtc-integration-researcher | P0-01 | done |
| R-03 | Исследование Tauri | product-research-architect | P0-01 | done |
| R-04 | Исследование дизайна | product-designer | P0-01 | done |
| T-00a | Проверка формата агентов | team-lead | P0-01 | done |
| T-00b | Роли агентов и гигиена репозитория | team-lead | T-00a | done |
| T-04 | Логотип (камера с сердцем) | product-designer | T-00b | done (review fixes pending) |
| T-01 | Документы: PRODUCT, ROADMAP, TASKS, ADR, research | product-research-architect | R-01..R-04 | done |
| QA-01 | Review документов (T-01) | qa-security-engineer | T-01 | done |
| MSVC | Установка MSVC Build Tools 2022 + Windows SDK (admin, пользователь) | user | — | in progress |
| S-01 | Spike захвата (WGC, рамка, occlusion, resize) | windows-rust-engineer | MSVC | blocked (MSVC) |
| ADR-0001-final | ADR-0001 final (после S-01) | product-research-architect | S-01 | todo |
| T-02 | Architecture / perf / test / security docs | product-research-architect | S-01, ADR-0001-final | todo |
| P2-01 | Скелет core crate | windows-rust-engineer | ADR-0001-final, T-02 | todo |
| P2-02 | Перечисление источников (окон) | windows-rust-engineer | P2-01 | todo |
| P2-03 | WGC capture service | windows-rust-engineer | P2-01 | todo |
| P2-04 | Модель регионов | windows-rust-engineer | P2-01 | todo |
| P2-05 | Overlay window manager | windows-rust-engineer | P2-03 | todo |
| P2-06 | Card renderer с формами | graphics-performance-engineer | P2-05 | todo |
| P2-07 | Hotkeys (вкл. выход из click-through) | windows-rust-engineer | P2-05 | todo |
| P2-08 | Persistence настроек | windows-rust-engineer | P2-04 | todo |
| P2-09 | Tray | windows-rust-engineer | P2-10 | todo |
| P2-10 | Tauri shell + commands | windows-rust-engineer | P2-01 | todo |
| P2-11 | Контракты через ts-rs | windows-rust-engineer | P2-10 | todo |
| P3 | Product UI | frontend-motion-engineer | P2-11 | todo |
| P4 | Appearance studio, пресеты, раскладки | team-lead | P3, P2-06 | todo |
| P5 | Оптимизация и QA | qa-security-engineer | P4 | todo |
| P6 | Release | build-release-engineer | P5 | todo |
| D-01 | Визуальное направление на пересмотре: пользователь прислал референсы (розово-лиловая пастель, пиксель-арт, сакура, мягкое стекло, тёмная ретро-сетка); готовятся 3 варианта на утверждение. Палитра в CLAUDE.md/R-04/логотипе не меняется до утверждения. | product-designer | — | superseded by D-03 |
| R-05 | Исследование Rust UI-тулкитов (Slint/egui/iced) и замен Tauri-плагинов (трей, хоткеи, single-instance, настройки, установщик) | product-research-architect | — | in progress |
| S-02 | Спайк: «Главная» на 1–2 Rust UI-тулкитах, замеры exe/RAM/CPU в простое/старт, сравнение с макетом D-03 | windows-rust-engineer | R-05, D-03, MSVC Build Tools | blocked |
| D-03 | Дизайн-система по референсам (светлая = реф. 1, тёмная = реф. 2), экран «Главная» + видеокарточка | product-designer | — | in progress |
| T-05 | Концепт-объяснялка docs/CONCEPT.md для обсуждения с GPT | team-lead | S-01, D-04 | done |
| T-06 | Write-up результатов S-01 | windows-rust-engineer | S-01 | in progress |
