# R-01 Захват окон и оверлей (Windows)

Вывод: для карточек с формами, цветовыми фильтрами и PNG-рамками — вариант B (WGC + D3D11/DirectComposition rendering): одна сессия Windows Graphics Capture (WGC) на источник, рендер в собственные окна через D3D11. DWM Thumbnail не даёт доступа к пикселям, поэтому фильтры и маски форм через API невозможны; A только как режим "без обработки" / fallback.

(Буквы вариантов как в ADR-0001: A = DWM Thumbnail, B = WGC + D3D11 в собственных нативных окнах, C = карточки в Tauri-webview — отклонён.)

## Сравнение

| Аспект | A: DWM Thumbnail | B: WGC + D3D11 |
|---|---|---|
| Несколько карточек на источник | каждая карточка — свой thumbnail handle со своим rcSource (мульти-handle не описан в доках, unverified) | одна сессия, кроп по ContentSize ([docs](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)) |
| Фильтры, формы, AA | нет; только opacity, fVisible, прямоугольники, рендер напрямую в destination ([docs](https://learn.microsoft.com/en-us/windows/win32/dwm/thumbnail-ovw)) | да, через шейдер |
| Свёрнуто / перекрыто / за экраном | unverified | unverified |
| Изменение размера источника | PowerToys фиксирует rcSource и не отслеживает ([source](https://raw.githubusercontent.com/microsoft/PowerToys/main/src/modules/CropAndLock/CropAndLock/ThumbnailCropAndLockWindow.cpp)) | меняется ContentSize; Recreate() сбрасывает кадры |
| Закрытие источника | не документировано; PowerToys не обрабатывает | `GraphicsCaptureItem.Closed`, срабатывает и при подмене окна приложением ([docs](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscaptureitem.closed)) |
| Обрезка по форме | SetWindowRgn — unverified | в шейдере / swap chain |
| Рисование поверх | unverified | собственные слои |
| Chromium/Electron | n/a | unverified, ожидается работа (захватывается DWM-композиция) |

## Прочее

- Защищённый контент: `SetWindowDisplayAffinity` с `WDA_EXCLUDEFROMCAPTURE` (с 2004) ([docs](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)).
- Жёлтая рамка WGC — по умолчанию. Отключение: `RequestAccessAsync(Borderless)` и capability `graphicsCaptureWithoutBorder`; поведение для unpackaged exe — unverified ([docs](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired)).
- FPS: `Direct3D11CaptureFramePool.CreateFreeThreaded`; `MinUpdateInterval` на 26100+, семантика неясна; README windows-capture: "limits the update rate but does not guarantee a constant frame rate". План: троттлинг на стороне приложения.
- Курсор: `IsCursorCaptureEnabled` (с 2004).
- Рендер (B): `CreateSwapChainForComposition` требует `FLIP_SEQUENTIAL` и `SCALING_STRETCH`, привязка через `IDCompositionVisual::SetContent`. Premultiplied alpha — unverified. `WS_EX_NOREDIRECTIONBITMAP` + LAYERED/SetWindowRgn — unverified. Нужны `WS_EX_TOPMOST`, `WS_EX_TOOLWINDOW`, `WS_EX_NOACTIVATE`; `WS_EX_TRANSPARENT` для click-through.

## Open source

- PowerToys Crop And Lock (MIT): thumbnail-режим использует `DwmRegisterThumbnail` / `DwmUpdateThumbnailProperties` в окне `WS_OVERLAPPEDWINDOW`; reparent-режим несовместим со многими приложениями ([docs](https://learn.microsoft.com/en-us/windows/powertoys/crop-and-lock)); путь `src/modules/CropAndLock/CropAndLock/`.
- OnTopReplica (LorenzCK/OnTopReplica, MS-RL): DWM thumbnails; активность неясна (последний релиз ~2018, unverified).
- windows-capture 2.0.1 (MIT): `Frame::as_raw_texture() -> &ID3D11Texture2D` подтверждён; `buffer()` / `buffer_crop()`; выбор по HWND не подтверждён.
- Крейт `windows`: последний 0.101.0 (2026-11-30, MIT OR Apache-2.0), но tauri 2.13 использует 0.62.
- Features: `Graphics_Capture`, `Graphics_DirectX_Direct3D11`, `Win32_Graphics_Dwm`, `Win32_Graphics_Direct3D11`, `Win32_Graphics_Dxgi`, `Win32_Graphics_DirectComposition`, `Win32_UI_WindowsAndMessaging`, `Win32_UI_HiDpi`, `Win32_System_WinRT`, `Win32_System_WinRT_Graphics_Capture`, `Win32_System_WinRT_Direct3D11`.
- `IGraphicsCaptureItemInterop::CreateForWindow` — Win10 1903+.

## Рекомендация

Один D3D11 device + одна WGC-сессия на источник; каждая карточка — отдельное top-level окно с DComp/flip swap chain; формы, фильтры, PNG-рамки — в шейдере; троттлинг 30 FPS на стороне приложения; A — fallback.

## Что проверить (по приоритету)

1. Снятие жёлтой рамки в unpackaged exe.
2. Кадры WGC при свёрнутом / перекрытом / внеэкранном окне.
3. Захват Chromium/Electron и `WDA_EXCLUDEFROMCAPTURE`.
4. Resize и `Closed` → Recreate / reconnect.
5. Стоимость GPU нескольких карточек при 30 FPS.
6. Click-through и drag через `WM_NCHITTEST` с DPI.
7. Для A: перекрытие, сворачивание, клип `SetWindowRgn`, слой поверх thumbnail.
