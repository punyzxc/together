# ADR-0001: Пайплайн захвата и оверлея

- Статус: **Proposed** (финальное решение после spike S-01)
- Источники: [R-01](../research/R-01-capture.md)

## Контекст

Карточка — живой регион окна-источника (Discord, Telegram, браузерный звонок) в borderless always-on-top окне с формами, рамками, click-through. Нужно несколько карточек на источник, фильтры/маски форм, малая нагрузка на CPU/GPU и RAM.

## Варианты

**A. DWM Thumbnail** (`DwmRegisterThumbnail`). Дёшево, но нет доступа к пикселям: фильтры и маски форм невозможны, поведение при resize/close/minimize не документировано (unverified). Мульти-handle на один источник — unverified.

**B. WGC + D3D11 в собственных нативных окнах.** Одна сессия WGC на источник, кроп по ContentSize, рендер каждой карточки в своём top-level окне (DComp/flip swap chain), формы/фильтры/PNG-рамки в шейдере. Закрытие источника — `GraphicsCaptureItem.Closed`.

**C. Гибрид: карточки рендерятся в Tauri-webview.** **Отклонён**: кадры через IPC/webview на каждую карточку нарушают perf-правила (копирование кадров, JSON/IPC не для высокой пропускной способности, лишние WebView2-процессы и RAM).

## Решение-кандидат

**B** как основной пайплайн; **A** — опциональный fallback / режим "lightweight, без эффектов". Окончательно — по результатам S-01.

## Последствия

- Нужен собственный render-слой (D3D11, шейдеры, DComp) и выделенный overlay-поток (см. ADR-0002).
- Троттлинг ~30 FPS на стороне приложения (`MinUpdateInterval` не гарантирует постоянный FPS).
- Жёлтая рамка WGC и работа в unpackaged exe — главный риск; если рамку не убрать, меняется UX и, возможно, выбор в пользу A.
- Защищённые окна (`WDA_EXCLUDEFROMCAPTURE`) не захватываются — пользователю нужно сообщение.
- Требуется обработка Recreate/reconnect при resize и Closed.

## Эксперименты (подтвердить/опровергнуть)

1. Снятие жёлтой рамки в unpackaged exe (`RequestAccessAsync(Borderless)`, capability `graphicsCaptureWithoutBorder`).
2. Кадры WGC при свёрнутом / перекрытом / внеэкранном окне.
3. Захват Chromium/Electron и `WDA_EXCLUDEFROMCAPTURE`.
4. Resize и `Closed` → Recreate / reconnect.
5. Стоимость GPU нескольких карточек при 30 FPS.
6. Click-through и drag через `WM_NCHITTEST` с DPI.
7. Для A: перекрытие, сворачивание, клип `SetWindowRgn`, слой поверх thumbnail.
