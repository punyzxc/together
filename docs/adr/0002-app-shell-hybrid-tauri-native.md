# ADR-0002: Оболочка приложения — гибрид Tauri + нативные окна

- Статус: **Superseded by [ADR-0006](0006-native-rust-ui-slint.md)** (Product Reset: без Tauri/WebView2)
- Источники: [R-03](../research/R-03-tauri.md)

## Контекст

Нужен современный UI (React/WebView2) и при этом лёгкий, низкозадержечный оверлей. WebView2 требует STA UI-поток с message pump и порождает несколько процессов.

## Решение

- Tauri 2 (2.13.x) хостит **только главный control UI** (одно окно WebView2).
- Карточки оверлея — **нативные Win32-окна**, принадлежащие выделенному Rust overlay-потоку: собственный message loop (`CreateWindowExW`), MTA для WinRT/WGC, собственный D3D11 device.
- UI <-> core: типизированные Tauri commands + низкочастотные события. **Видеокадры через IPC не передаются.**
- В режиме оверлея главное окно можно скрывать или уничтожать для экономии RAM WebView2 (эффект подлежит измерению).
- Пиновать `windows = "0.62"` для единства с tauri/wry/tao; проверять `cargo tree -d`.

## Последствия

- Два мира: webview-UI и native render; общение только через узкий контракт (ADR-0005).
- Потоки: UI/STA (tauri), overlay (MTA, свой цикл), capture callbacks (free-threaded frame pool).
- Крейт `windows` не обновляем до 0.101, пока tauri/wry/tao на 0.62.
- Capabilities минимальны (`core:event:default`), команды ограничиваются через `AppManifest::commands`.
- Нужны меры для не-ASCII путей при сборке NSIS (см. R-00, R-03).
- Открытые вопросы: HWND из Tauri через raw-window-handle (`hwnd()` unverified), поведение hide/destroy главного окна и память WebView2.
