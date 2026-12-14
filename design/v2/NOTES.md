# D-10 — design system v2: рабочие заметки

## Чекпоинты
1. Offscreen-рендер проверен на спайке: свой `slint::platform::Platform`, который выдаёт `MinimalSoftwareWindow`, + `Window::take_snapshot()` → PNG. Оконного бэкенда в сборке нет вообще (`cargo tree` без winit/femtovg/skia; tiny-skia — растеризатор resvg). Видимых окон не было и быть не может.
   - SVG без бэкенда не грузились (`load_image_from_embedded_data` отсутствует): в winit-сборке фича `i-slint-core/svg` включается транзитивно. В preview-крейте включена явно (`i-slint-core` с `image-decoders`, `svg`, та же версия =1.19.1).
   - Inter 400/500/600 (static TTF из Inter 4.1, OFL) различаются в рендере; кириллица корректна.
   - Lucide SVG + `colorize` работают; `AboutSlint` рисуется.
2. Шрифты: `design/v2/fonts` (Inter-Regular/Medium/SemiBold, OFL-Inter.txt). Иконки: `design/v2/icons` (Lucide, ISC + MIT для иконок из Feather).

## Инструменты
- Skill tool (`design:*`, `emil-design-eng`) и context7 в этой сессии недоступны: решения приняты по тексту задачи, исходникам slint 1.19.1 из cargo registry и docs.rs (WebFetch).

## Решения по палитре
См. DESIGN_SYSTEM.md, раздел «Контраст».
