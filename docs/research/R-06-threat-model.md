# R-06: Модель угроз и ревью приватности

Статус: дизайн-ревью до Alpha (T-23). Реализации ещё нет: всё ниже относится к целевой архитектуре (ARCHITECTURE.md). Ссылки "AGENTS.md: Dev rules" означают раздел Dev rules (правило Privacy и соседние). Непроверенные утверждения помечены "(не проверено)".

## 1. Область и допущения
- Together локальный Win32/Rust-процесс без сети в MVP, без аккаунта и телеметрии (PRODUCT.md, ARCHITECTURE.md "Границы приватности").
- Атакующий: (а) локальное вредоносное ПО того же пользователя (без админа); (б) удалённый участник звонка или будущий пир Effects Sync; (в) ошибка самого приложения (утечка по небрежности); (г) цепочка поставок.
- Вне области: компрометация ОС с правами администратора/ядра, физический доступ, безопасность самого Discord.

## 2. Активы
| Актив | Чувствительность | Где живёт |
|---|---|---|
| A1. Кадры звонка (лица, содержимое чата в кадре) | высокая | только GPU-текстуры WGC, пул кадров; не на диск/в сеть |
| A2. Список окон и их заголовки | средняя (заголовки могут содержать имена, темы) | память Source Discovery; в UI только по выбору |
| A3. Выбор источника и регионы/слоты участников | средняя | память, Layout/Settings |
| A4. Settings/Layout (`%APPDATA%\Together\settings.json`) | низкая, но целостность важна | диск, версионированный JSON |
| A5. Целостность бинарника и DLL | высокая | диск/процесс |
| A6. Доступность управления (выход из click-through, фокус пользователя) | высокая | процесс |
| A7. Будущие сообщения Effects Sync (appearance, reactions) | средняя | сеть, Phase 7 |
| A8. Дампы и логи | высокая, если содержат A1/A2 | диск (`%LOCALAPPDATA%`, WER) |

## 3. Границы доверия
```
 [Пользователь] --явное действие--> (TB1) [UI: Slint, UI-поток]
                                              | каналы команд/событий (без кадров)
 [Окно звонка: Discord/др.] ==WGC==> (TB2) [Capture/overlay-поток]
   (чужой процесс, не доверяем          |  один D3D11 device
    содержимому и заголовку)            v
                               [GPU: общая текстура -> кроп+шейдер -> DComp]
                                        |            \
                                        |             `--> (TB3) окна карточек
                                        |                  (видны всем ПО на экране)
 [Диск: settings.json, логи, WER] <-(TB4)- запрещено для кадров/заголовков
 [Файлы пользователя: PNG-рамки]  --(TB5)--> декодер в процессе
 [ОС: загрузка DLL, SmartScreen]  --(TB6)--> exe при запуске/установке
 [Сеть, Phase 7: пиры Effects Sync] --(TB7)--> парсер сообщений  (нет в MVP)
```
- TB1: любое действие захвата инициирует только пользователь.
- TB2: данные из захваченного окна недоверенные (размеры, пиксели, заголовок).
- TB3: оверлей публично виден на экране; захват экрана третьими программами выходит за рамки.
- TB4-TB7: всё, что пересекает границу процесса, валидируется (см. таблицу).

## 4. Таблица угроз (STRIDE)
S spoofing, T tampering, R repudiation, I information disclosure, D denial of service, E elevation of privilege.
Столбец "Где закреплено": AGENTS.md (Dev rules), ARCH (ARCHITECTURE.md), P-n (предлагаемая задача, раздел 6).

| # | Угроза (STRIDE) | Влияние | Вероятность | Меры | Где закреплено |
|---|---|---|---|---|---|
| 1 | Захвачено не то/приватное окно (S, I): автоподбор по заголовку/классу выбирает чужое окно; при Reconnect привязка к другому окну | высокое | средняя | Захват только после выбора в picker (`GraphicsCapturePicker` или собственный список с явным подтверждением); без автозахвата при старте; при смене/потере источника и неоднозначности Reconnect требует повторного подтверждения; индикатор "идёт захват" в UI/tray; запрет захвата собственных окон Together | AGENTS.md: Dev rules (Privacy); ARCH "Жизненный цикл источника" (Lost/Reconnect, подтверждение); P-1 |
| 2 | Кадры утекли на диск/в логи/в дамп (I): отладочные скриншоты, readback в горячем пути, WER-минидамп с памятью процесса | высокое | низкая-средняя | Нет записи кадров и снимков на диск; нет readback в горячем пути (исключение только низкочастотные превью T-13, без сохранения); для сбоев: собственный фильтр исключений с `MiniDumpWithoutFullMemory`/без `MiniDumpWithFullMemory`, либо не включать LocalDumps для процесса (WER по умолчанию дампы не пишет, пока не настроен `LocalDumps`, не проверено на целевой сборке); VRAM-содержимое в минидампы пользовательского режима не попадает как таковое, но CPU-копии кадров (превью) попасть могут (не проверено); автотест "grep по логам/каталогам на PNG/BMP/сырые кадры" | AGENTS.md: Dev rules (кадры не на диск и не в сеть, без readback); ARCH "Хранение настроек", "Поток данных"; P-2, P-3 |
| 3 | Заголовки окон в логах/отчётах (I) | среднее | средняя | Не логировать заголовки (только числовой handle-тип, `SourceKind`, размер); в UI заголовок показывать только в picker; логи без путей пользователя; ревью `tracing`-вызовов на поля с заголовками; лог ротируется и ограничен по размеру | AGENTS.md: Dev rules (не логировать заголовки); ARCH "Participant Mapping" (без имён и заголовков в логах); P-3 |
| 4 | Click-through ловушка (D): карточки пропускают клики, пользователь не может вернуть управление | среднее | средняя | Всегда рабочий глобальный hotkey выхода; дублирующий выход через tray-меню; опциональный таймаут автоотключения click-through; при потере регистрации hotkey (`RegisterHotKey` вернул ошибку) click-through не включается; сброс click-through при старте; (в S-01 click-through проверен только в layered-режиме, KNOWN_ISSUES) | AGENTS.md: Dev rules (click-through имеет hotkey-выход); ARCH (System Integration: tray, hotkeys); P-4 |
| 5 | Кража фокуса/мешающий оверлей (D, UX) | низкое-среднее | средняя | Окна карточек `WS_EX_NOACTIVATE` (+`WS_EX_TOOLWINDOW`), показ через `SW_SHOWNOACTIVATE`, нет `SetForegroundWindow` при обновлениях; always-on-top не поверх exclusive-fullscreen игр без явного режима (не проверено); тест "фокус не меняется" в off-screen режиме | AGENTS.md: Dev rules (не красть фокус; карточки не крадут фокус); ARCH "Overlay Engine"; P-5 |
| 6 | Автозапуск без согласия (E, persistence) | среднее | низкая | Автозапуск выключен по умолчанию, включается явным переключателем; только HKCU `Run` (без служб, без планировщика с повышением), удаляется при выключении и при деинсталляции; автозапуск не включает захват (только tray) | ARCH "System Integration" (автозапуск); AGENTS.md: Dev rules (захват только по явному действию); P-6 |
| 7 | DLL search-order hijacking (E): подмена DLL рядом с exe или в CWD | высокое | низкая | В начале `main`: `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 \| LOAD_LIBRARY_SEARCH_APPLICATION_DIR)`, `SetDllDirectoryW("")`; загрузка системных DLL через `LOAD_LIBRARY_SEARCH_SYSTEM32`; установка в каталог, недоступный на запись обычному пользователю (Program Files), либо предупреждение для portable-режима; статическая линковка CRT | ARCH (System Integration; пока не описано); P-7 |
| 8 | Неподписанный бинарник/SmartScreen (S, T): пользователь обходит предупреждение; подмена загрузки | среднее | высокая (для неподписанного) | Подпись Authenticode (сертификат: решение человека, не агента), публикация SHA-256 в релизе, воспроизводимая сборка из CI; до подписи: честная инструкция в README о предупреждении, без советов отключать защиту; SmartScreen-репутация копится со временем (не проверено для данного издателя) | ARCH (не описано); P-8 |
| 9 | Цепочка поставок: вредоносная/уязвимая зависимость cargo (T, E) | высокое | низкая | Минимум зависимостей, лицензия и обоснование (CLAUDE.md Dev rules); `Cargo.lock` в репозитории, сборка с `--locked`; `cargo-deny` (advisories, licenses, bans, sources) и `cargo-audit` в CI; ограничение источников реестра crates.io; ревью новых зависимостей и build.rs/proc-macro | CLAUDE.md: Dev rules (минимум зависимостей, лицензии); P-9 |
| 10 | Подмена/порча settings.json (T, D) | среднее | низкая-средняя | Схема и `version`, строгая десериализация (`deny_unknown_fields` для критичных секций, не проверено), лимиты: размер файла (например, до 1 MiB), число карточек/слотов, диапазоны чисел (размеры, радиус, FPS), длина строк; валидация путей (никаких UNC/устройств); атомарная запись temp+rename; битый файл: бэкап и значения по умолчанию; файл не содержит секретов и исполняемого содержимого; не хранит выбор окна, ведущий к автозахвату | ARCH "Хранение настроек"; ARCH "Ошибки"; P-10 |
| 11 | Пользовательские PNG-рамки/декор: уязвимость декодера, "decompression bomb" (T, D, E) | среднее | низкая | Декодер на безопасном Rust (`png` crate) с лимитами: макс. размер файла, макс. ширина/высота и общее число пикселей, лимит памяти декодера (`Limits`), отказ при превышении; декодирование вне UI-потока, таймаут; загрузка только из выбранного пользователем файла; пересжатие в GPU-текстуру, исходный файл не изменяется; fuzz-тест | ARCH "Effects Engine" (не исполняет чужой код); P-11 |
| 12 | Будущий Effects Sync: исполнение кода/шейдеров из сообщений, перегрузка, спуфинг участника (T, S, D, E) — Phase 7 | высокое | n/a (нет в MVP) | Только данные, выбирающие встроенные параметры (`CardAppearance` без кода, шейдеров, пикселей); нет media/кадров/биометрии; строгая схема и `version`, неизвестные поля отклоняются; лимит размера сообщения, частоты (rate limit на пира) и числа пиров; значения клампятся в допустимые диапазоны; пользователь может отключить чужие эффекты глобально и по участнику; сеть только с явного включения, без неё приложение полностью офлайн; идентификатор участника недоверенный, привязка к плитке только локально | ADR-0007; ARCH "Модель оформления", "Границы приватности"; P-12 |
| 13 | Защищённый/DRM контент (I, правовой риск) | среднее | средняя | Не обходить: окна с `WDA_EXCLUDEFROMCAPTURE` и защищённый контент WGC отдаёт чёрным или не отдаёт; Together честно показывает "источник защищён/кадры не поступают", без попыток обхода (хуки, инъекции, смена режима отображения); текст сообщения в UI; (поведение WGC на конкретных защищённых окнах не проверено, KNOWN_ISSUES) | AGENTS.md: Dev rules (без обхода DRM); PRODUCT.md (обещания приватности); KNOWN_ISSUES (защищённые окна); P-13 |
| 14 | Инъекция/чтение чужого процесса (E): соблазн читать DOM/память Discord для точного маппинга | высокое | низкая | Запрещено: только пиксели WGC и публичные окна/UIA; без токенов, без приватных API, без `WriteProcessMemory`/хуков; в CI проверка списка импортов (`dumpbin /imports`) на `WriteProcessMemory`, `CreateRemoteThread`, `SetWindowsHookEx` | AGENTS.md: Dev rules (без инъекций, токенов, приватных API); P-14 |
| 15 | Доступ к микрофону/камере (I) | высокое | низкая | Не запрашивать и не объявлять capability `microphone`/`webcam`; в манифесте/импортах нет API аудио- и камера-захвата; тест на отсутствие Media Foundation capture/WASAPI capture в зависимостях | AGENTS.md: Dev rules; PRODUCT.md; P-14 |
| 16 | Несколько экземпляров/IPC (S, D) | низкое | низкая | Single instance через именованный mutex; передача команды второму экземпляру только по локальному каналу с ACL текущего пользователя, без передачи кадров | ARCH "System Integration (single instance)" |
| 17 | Телеметрия/сеть "по умолчанию" (I) | высокое | низкая | В MVP нет сетевого кода; тест: приложение без сетевых соединений за 30 минут (netstat/Process Monitor, вручную) | ARCH "Границы приватности"; P-3 |

## 5. Выводы и приоритет
1. До Alpha обязательны: P-1, P-2, P-3, P-4, P-5, P-7, P-14 (прямые privacy-обещания продукта).
2. До публичного релиза: P-6, P-8, P-9, P-10, P-11, P-13.
3. Phase 7: P-12 (до начала разработки транспорта; прежде всего схема сообщений и лимиты).
4. Остаточные риски: стороннее ПО может записывать экран и видеть карточки (граница TB3 не защищена); содержимое показанного оверлея зависит от доверия пользователя к собственной машине.
5. Чёрная карточка не равна ошибке: UI должен различать "защищено", "свёрнуто" (S-01: свёрнутое окно не отдаёт кадры), "потеряно".

## 6. Источники
- Windows Graphics Capture, `GraphicsCaptureSession` и picker: https://learn.microsoft.com/en-us/windows/uwp/audio-video-camera/screen-capture
- `GraphicsCapturePicker`: https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturepicker
- `SetWindowDisplayAffinity` / `WDA_EXCLUDEFROMCAPTURE`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity
- Extended window styles (`WS_EX_NOACTIVATE`, `WS_EX_TRANSPARENT`, `WS_EX_LAYERED`): https://learn.microsoft.com/en-us/windows/win32/winmsg/extended-window-styles
- `RegisterHotKey`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey
- Dynamic-link library security: https://learn.microsoft.com/en-us/windows/win32/dlls/dynamic-link-library-security
- `SetDefaultDllDirectories`: https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-setdefaultdlldirectories
- Dynamic-link library search order: https://learn.microsoft.com/en-us/windows/win32/dlls/dynamic-link-library-search-order
- Collecting user-mode dumps (WER LocalDumps): https://learn.microsoft.com/en-us/windows/win32/wer/collecting-user-mode-dumps
- `MiniDumpWriteDump` и `MINIDUMP_TYPE`: https://learn.microsoft.com/en-us/windows/win32/api/minidumpapiset/nf-minidumpapiset-minidumpwritedump
- Microsoft Defender SmartScreen: https://learn.microsoft.com/en-us/windows/security/operating-system-security/virus-and-threat-protection/microsoft-defender-smartscreen/
- Authenticode / подпись кода: https://learn.microsoft.com/en-us/windows/win32/seccrypto/cryptography-tools
- Run keys для автозапуска: https://learn.microsoft.com/en-us/windows/win32/setupapi/run-and-runonce-registry-keys
- cargo-deny: https://embarkstudios.github.io/cargo-deny/ ; cargo-audit: https://github.com/rustsec/rustsec/tree/main/cargo-audit ; RustSec: https://rustsec.org/
- STRIDE: https://learn.microsoft.com/en-us/azure/security/develop/threat-modeling-tool-threats
- Внутренние: PRODUCT.md, ARCHITECTURE.md, KNOWN_ISSUES.md, ADR-0001, ADR-0007, spikes/s01-capture/RESULTS.md.
- Поведение API здесь описано по документации; на реальной сборке Together ничего из перечисленного не запускалось (не проверено).

## Предлагаемые задачи
(Issues не создаются; названия для капитана.)
- P-1 "Capture: явный выбор источника и повторное подтверждение": нет захвата без действия пользователя; при смене/неоднозначном Reconnect запрашивается подтверждение; тест на отсутствие автозахвата при старте.
- P-2 "Crash dumps: политика WER/MiniDump без памяти кадров": принято и проверено решение (свой фильтр с `MiniDumpWithoutFullMemory` или без дампов), проверка на тестовом падении, что дамп не содержит тестового паттерна кадра.
- P-3 "Privacy tests: нет кадров на диске, заголовков в логах, сети": автотест/скрипт ищет изображения и заголовки-маркеры в логах и `%APPDATA%`, нет сетевых соединений за сеанс.
- P-4 "Click-through: hotkey, tray и таймаут выхода": выход работает при включённом click-through (hotkey и tray), опциональный таймаут, click-through не включается без зарегистрированного hotkey.
- P-5 "Overlay: no-activate и тест фокуса": карточки не меняют foreground-окно при показе/обновлении (off-screen тест).
- P-6 "Автозапуск: выкл. по умолчанию, HKCU Run, очистка": переключатель в настройках, запись удаляется при выключении, автозапуск не стартует захват.
- P-7 "Hardening: SetDefaultDllDirectories при старте": вызовы в начале main, тест/скрипт показывает, что DLL из CWD не загружается.
- P-8 "Release: подпись Authenticode и SHA-256": релиз подписан или в README честно указано предупреждение SmartScreen, опубликованы хэши.
- P-9 "CI: cargo-deny и cargo-audit, сборка --locked": CI падает на advisories/неразрешённых лицензиях/источниках.
- P-10 "Settings: валидация схемы и лимиты": лимиты размера и диапазонов, тесты на битые/огромные/враждебные файлы без паники.
- P-11 "Custom PNG: лимиты декодера и fuzz": отказ при превышении размера/пикселей/памяти, fuzz-тест без паник.
- P-12 "Effects Sync: спецификация сообщений и лимитов (Phase 7)": схема, размеры, rate limit, отключение чужих эффектов, нет кода и media.
- P-13 "Защищённый контент: честное состояние в UI": при `WDA_EXCLUDEFROMCAPTURE`/чёрных кадрах показывается объяснение, обхода нет; проверено на тестовом окне.
- P-14 "CI: аудит импортов и capability": в бинарнике нет импортов инъекции и аудио/камера-захвата.
