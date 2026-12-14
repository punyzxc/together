# S-01: WGC vs DWM Thumbnail — результаты

Статус: итоги по ранее полученным логам (`evidence/results-full.txt`). При написании этого файла ничего не запускалось.
Агент, проводивший прогон, оборвался до написания отчёта; пользователь работал за ПК во время прогона (см. аномалии).

## Окружение
- Windows 11 Pro 10.0.26300; экран шириной 1920 px (из кода/комментариев сценариев). Масштаб DPI, число мониторов, модель GPU в логах не записаны.
- rustc/cargo 1.100.1; крейт `windows` 0.62 (`Cargo.toml`); процесс `PER_MONITOR_AWARE_V2` (`util.rs`).
- Источники: свой `testsrc` (D3D, счётчик кадров + полосы) и Edge `--app` с HTML (canvas + CSS-анимация, `edge.rs`). Discord/Telegram не использовались.
- Сценарии: 2 карточки, регионы `100,100,360,240` и `400,120,300,300`, формы `rounded,heart`, 30 fps, окно-фон 1640x620.

## Как воспроизвести (команды из исходников; в рамках T-06 НЕ запускались)
```
cd spikes/s01-capture
cargo build --release
target\release\s01.exe experiments [--what all] [--src testsrc|edge] [--only ...] [--tag NAME] [--quick]
# ручные режимы:
s01 testsrc            # источник
s01 wgc --pid <PID> --regions "100,100,360,240;400,120,300,300" --pos "900,40;1290,40" --shape rounded,heart --fps 30 [--ct-mode layered|transparent] [--ct-start] [--no-borderless]
s01 dwm --pid <PID> (те же аргументы)
powershell -File gpu.ps1 -Pids <pid>,<pid> -Seconds 60   # счётчик \GPU Engine(*)\Utilization Percentage
```
`experiments` создаёт дочерние процессы и мигает экраном (на нём уже были мерцания) — запускать только осознанно.

## Что реализовано в коде (по исходникам)
- `wgc.rs`: один D3D11-девайс, одна сессия WGC (`CreateFreeThreaded`, пул 3 кадра), N окон-карточек (DComp swap chain); `IsCursorCaptureEnabled(false)`; `RequestAccessAsync(Borderless)` + `SetIsBorderRequired(false)`; `FrameArrived` с `Recreate` пула при смене `ContentSize`; политика `scale|clamp` для регионов при resize; `GraphicsCaptureItem.Closed`; троттлинг до заданного fps; хоткей Ctrl+Shift+X, автовосстановление click-through по таймауту.
- `gpu.rs`: шейдер форм (0 rounded, 1 circle, 2 heart) с обводкой. В прогонах использованы только rounded и heart; circle не запускался.
- `overlay.rs`: borderless topmost карточки, hit-test (drag/угловой resize), `set_click_through` в двух режимах: `WS_EX_TRANSPARENT` и `WS_EX_TRANSPARENT|WS_EX_LAYERED`.
- `dwm.rs`: `DwmRegisterThumbnail` на карточку со своим `rcSource`; формы через `SetWindowRgn`; опрос `DwmQueryThumbnailSourceSize` / `DwmUpdateThumbnailProperties` раз в секунду.
- Не реализовано: PNG-рамки, цветовые фильтры, `WDA_EXCLUDEFROMCAPTURE`-проверка, мульти-монитор логика.

## Сценарии (RESULTS: results-full.txt), 6 с на сценарий
`arr` = FrameArrived/s; `pres` = presented/s по двум карточкам; `vis` = visual_changes/s по двум карточкам.

| Сценарий | WGC testsrc | WGC edge | DWM testsrc (vis) | DWM edge (vis) |
|---|---|---|---|---|
| a normal | arr 52.8, pres 30.6/30.6, vis 29.5/25.4 | arr 41.3, pres 28.8, vis 24.9/0.0 | 51.2/47.4 | 46.2/47.9 |
| b перекрыт своим окном | arr 52.0, pres 30.7, vis **0.0/0.0** | arr 39.3, pres 25.7, vis 28.0/0.0 | 40.6/43.0 | 54.3/62.6 |
| c частично за экраном | arr 45.3, pres 30.5, vis **0.0/0.0** | arr 40.7, pres 27.8, vis 29.4/0.0 | 41.3/44.5 | 52.3/55.5 |
| d1 свёрнут | arr 0.0, pres 0.0, vis 0/0 | то же | vis 0/0 | vis 0/0 |
| d2 восстановлен | arr 52.0, pres 30.5, vis **0.0/0.0** | arr 52.8, pres 30.5, vis 29.9/0.0 | 47.2/49.5 | 48.5/52.0 |
| e resize 816x489 -> 1000x580 | arr 47.3, pres 29.3, vis 59.4/0.0 | arr 43.8, pres 30.7, vis 59.1/0.0 | 48.4/45.9 | 51.9/51.4 |
| f закрыт | `Closed` через 0.016 с | `Closed` через 0.046 с | ошибка 0x80070057 через 0.90 с (опрос) | то же через 0.23 с |

Ограничения измерения:
- DWM: у дочернего процесса нет счётчика кадров (`arrived=0`, `presented` пусто): DWM рисует thumbnail сам. `presented/s` у DWM НЕ измеряется тем же счётчиком, сравнивать с WGC можно только по `visual_changes/s`.
- `visual_changes/s` — хэш пикселей экрана в прямоугольнике карточки, 2 с на карточку последовательно (GDI-снимок). Значения >60 и различия 40-62 для DWM — шум метода, не fps.
- Вторая карточка Edge часто 0.0: регион содержит мало движущегося (вероятно, свойство региона; не проверено).

Что видно из таблицы:
- WGC: свёрнутое окно = кадры не приходят (0 arr), после restore поток возобновляется; Edge при перекрытии/уходе за экран: карточка 1 продолжает меняться (28-29/с).
- DWM: перекрытие/за экран/resize работают, свёрнутое окно = картинка замирает (vis 0).
- **Неразрешённая аномалия:** WGC+testsrc в b, c, d2 дал vis 0.0/0.0 при arr ~50/с и pres ~30/с (в d2 окно видимо и не перекрыто). То есть кадры приходят и презентуются, но картинка на экране не меняется. Причина не установлена (заморозка собственной анимации testsrc, дубли кадров, артефакт метода?). WGC на Edge в тех же сценариях меняется. По testsrc "WGC видит перекрытое/внеэкранное окно" НЕ доказано; по Edge — косвенно да (vis 28-29, без скриншота).

## 60 с, 2 карточки, 30 fps (ресурсы)
| Режим/источник | cpu 1 ядро avg | cpu all avg | peak WS | peak private | presented/s | dwm.exe 3D avg/max |
|---|---|---|---|---|---|---|
| WGC testsrc | 6.25% | 0.52% | 53.0 MB | 57.4 MB | 20.3/20.3 (источник свёрнут к концу: не репрезентативно) | 2.77% / 5.76% |
| WGC edge | 4.40% | 0.37% | 53.7 MB | 58.5 MB | 30.2/30.2 | строк GPU в логе нет |
| DWM testsrc | 0.10% | 0.01% | 9.2 MB | 1.6 MB | n/a | 2.5% / 8.65% |
| DWM edge | 0.00% | 0.00% | 9.2 MB | 1.6 MB | n/a | 1.05% / 3.96% |

GPU (gpu.ps1, 30 сэмплов по 2 с): в выводе есть только строки `dwm.exe` (3d avg 1.05-2.77%, copy ~0.02-0.03%, остальные движки 0); строк для процесса s01 и источника НЕТ, поэтому GPU-стоимость самих карточек WGC не измерена. Разница dwm.exe между режимами (2.5-2.77 vs 1.05-2.5) смешана с работой пользователя за ПК и источником — вывода "WGC дороже/дешевле на GPU" сделать нельзя. Для WGC edge GPU-блока в логе нет вообще.

## Click-through и хоткей (results-full.txt, синтетический ввод)
- WGC, `layered` (WS_EX_TRANSPARENT|LAYERED): ON -> `WindowFromPoint` = окно под картой, клик дошёл (true); OFF по хоткею -> карточка снова ловит (false); анимация карточки при ON 59.8/с. Старт сразу в ON (`--ct-start`) и выход хоткеем работают. Хоткей Ctrl+Shift+X (SendInput) срабатывает оба раза. Вывод: **evidenced** для WGC-карточек.
- WGC, только `WS_EX_TRANSPARENT` (без LAYERED): ON, но клик НЕ проходит (WindowFromPoint = карточка). Для такого окна нужен `WS_EX_LAYERED`.
- WGC, прозрачный угол скруглённой карточки: `WindowFromPoint` = карточка, клик не прошёл — окно прямоугольное, углы не click-through.
- DWM: результаты противоречивы/инвертированы (layered ON: клик не дошёл и карточка не анимируется 0.0; при `--ct-start` "start state" = None, а второй хоткей включил ON). Считать click-through для DWM-режима не подтверждённым.
- Drag, resize мышью и WM_NCHITTEST при DPI > 100% в логах не проверялись.

## Рамка захвата (жёлтая)
- Код: `RequestAccessAsync(Borderless)` -> status 4 (значение enum здесь не расшифровано), `SetIsBorderRequired(false)` -> OK, `IsBorderRequired` читается как false.
- Скриншоты для сравнения (`border-requested-default`, `border-borderless-attempt`) пропущены защитой "shot guard". Визуально отсутствие рамки не подтверждено: **не выяснено**. Доказан только факт, что API принял false в unpackaged exe.

## Скриншоты (evidence/*.png, по 3.05 MB, прочитаны визуально)
- Пустой тёмный фон без содержимого (md5 d24ec20d...), как доказательство непригодны: wgc-testsrc-a-normal, -b-occluded, -d-minimized, -f-closed; dwm-testsrc-f-closed; dwm-edge-f-closed (6 файлов, идентичны).
- Пригодны для DWM: dwm-testsrc-a-normal (источник + 2 карточки с живым счётчиком), -b-occluded (источник закрыт синим окном, карточки показывают счётчик), dwm-testsrc-d-minimized и dwm-edge-d-minimized (карточки показывают последний кадр свёрнутого окна). На них карточки прямоугольные: скругление/сердце `SetWindowRgn` визуально НЕ применилось (причина не проверена).
- wgc-edge-d-minimized и wgc-edge-f-closed: видны скруглённая карточка и сердце с обводкой (шейдер форм работает), но содержимое — тусклый градиент и чёрное сердце, не похоже на источник. Как доказательство корректного захвата непригодны.
- Скриншоты WGC с корректным содержимым отсутствуют. Каждый PNG > 1 MB, поэтому `evidence/*.png` внесён в `.gitignore`; коммитить можно `results-full.txt` (22 KB).

## Аномалии
- "source minimized by an external actor (a)/(h); restored" в конце лога и "source minimized externally before a/h: restoring": вмешательство пользователя/системы, затронутые прогоны точно не определены (WGC testsrc 60 s закончился со свёрнутым источником; DWM testsrc 60 s перед стартом перезапускался), цифры по ним искажены.
- "shot guard ... backdrop not intact" на сценариях e и частично a/b у Edge и в тестах рамки: пиксель (2,617)/(2,310)/(650,2) чужого цвета в кадре фона — вероятно, посторонний always-on-top элемент на экране (в коде комментарий о такой полосе у края, x<30); скриншоты пропущены (SKIPPED), поэтому доказательств мало.
- DWM closed: 0x80070057 ("Параметр задан неверно") от `DwmUpdateThumbnailProperties`/`DwmQueryThumbnailSourceSize` — недокументированное поведение закрытого источника; события нет, закрытие определяется опросом (противоречит правилу "no polling" из CLAUDE.md, если не заменить на WinEvent hook; не проверялось).
- WGC testsrc b/c/d2 vis 0.0 при arr ~50/с (см. выше).
- DWM click-through (см. выше).
- Edge запускался из `C:\Program Files (x86)\...` с отдельным профилем в `scratch/edge-profile`.

## Не проверено
Мульти-монитор; DPI 125/150%; Discord, Telegram; защищённый контент (`WDA_EXCLUDEFROMCAPTURE`) и DRM; запуск упакованным (MSIX) с capability `graphicsCaptureWithoutBorder`; визуальное отсутствие рамки; GPU-нагрузка самих WGC-карточек; кадры WGC с содержимым (скриншоты); Recreate при resize (строки `EVENT ContentSize changed ...` в `results-full.txt` не попали; по логу видно лишь, что presented/s держится 29-31); circle; несколько прогонов для разброса (все числа — один прогон); Windows 10; другие GPU.

## Рекомендация для ADR-0001
Оставить B (WGC + D3D11/DComp, собственные окна) основным кандидатом, A (DWM) — fallback; статус ADR пока не менять на Accepted. Уверенность: средняя (~60%) в том, что B жизнеспособен, низкая в готовности к релизу.
Подтверждено прогоном: WGC даёт ~30 fps на 2 карточки на Edge (Chromium), CPU 0.37% всех ядер, ~55 MB, `Closed` приходит за <50 мс, свёрнутое окно = нет кадров, формы rounded/heart рисуются шейдером, click-through через LAYERED + хоткей работает. DWM: 9 MB, ~0 CPU, но без пикселей, закрытие только по опросу и ошибке, формы на скриншотах не применились.
Не доказано (блокирует Accepted): снятие жёлтой рамки на экране; захват перекрытого/внеэкранного testsrc (аномалия vis 0); корректное содержимое WGC на скриншоте; GPU-стоимость WGC; DPI/мониторы; реальный Discord/Telegram. Следующий шаг — тихий повторный прогон с чистым фоном, ручной снимок рамки и замер GPU по pid карточек.
