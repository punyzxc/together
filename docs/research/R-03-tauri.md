# R-03 Tauri 2 как оболочка

## Версии (на 2026-12-12)

tauri 2.13.0 (3.0.0-alpha избегать), tauri-build 2.8.0 (tauri-build versioned independently of tauri; exact version to be confirmed by cargo at scaffold time), @tauri-apps/cli 2.13.0, @tauri-apps/api 2.13.0, create-tauri-app 4.7.5, tauri-plugin-global-shortcut 2.4.1, tauri-plugin-store 2.5.1, tauri-plugin-single-instance 2.5.5, tauri-plugin-autostart 2.7.0, tauri-plugin-log 2.10.2.

## Факты

- Tray встроен в core за feature `tray-icon` (`TrayIconBuilder`, `Menu::with_items`, `MenuItem::with_id`) ([docs](https://v2.tauri.app/learn/system-tray/)); в 2.13 добавлен `showMenuOnRightClick`.
- HWND: `WebviewWindow::hwnd()` на docs.rs не найден (unverified); проверенный путь — raw-window-handle `window_handle()`.
- WebView2 должен жить на STA UI-потоке с message pump ([docs](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/threading-model)).
- Рекомендация: рабочий поток со своим циклом `CreateWindowExW` + свой D3D11 device, MTA для WinRT/WGC на этом потоке.
- Связь с фронтендом: emit-payload — JSON, не для высокой пропускной способности; Channels для упорядоченного стриминга ([docs](https://v2.tauri.app/develop/calling-frontend/)).
- Крейт `windows`: tauri 2.13, wry 0.58.2, tao 0.38.0 используют windows 0.62 и webview2-com 0.39; пиновать 0.62, проверять `cargo tree -d`.
- Capabilities в `src-tauri/capabilities`; команды приложения разрешены по умолчанию, ограничение через `AppManifest::commands` в build.rs; минимум permissions `["core:event:default"]` ([docs](https://v2.tauri.app/security/capabilities/)).
- Контракты: tauri-specta 2.0.0-rc.30 точно пинит specta rc; ts-rs 12.0.1 stable → рекомендация ts-rs + тонкие обёртки.
- Размер: официальной цифры нет; Cargo profile `lto`, `codegen-units=1`, `opt-level`, `strip`, `panic=abort` ([docs](https://v2.tauri.app/concept/size/)).
- Режимы установки WebView2: `downloadBootstrapper` (по умолчанию, 0 MB), `embedBootstrapper` (~1.8 MB), `offlineInstaller` (~127 MB), `fixedRuntime` (~180 MB) ([docs](https://v2.tauri.app/distribute/windows-installer/)).
- NSIS `installMode` по умолчанию `currentUser`.
- Память WebView2: несколько процессов; `MemoryUsageTargetLevel` Low, `TrySuspendAsync`, общий environment ([docs](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/performance)).
- `additionalBrowserArgs` заменяет умолчания wry (`--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection`).
- Не-ASCII: NSIS на ANSI может падать на не-ASCII именах файлов ([источник](https://nsis.sourceforge.io/It%27s_all_rubbish_when_I_use_a_non-ASCII_language)).
