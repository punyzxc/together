# R-13. Взаимодействие с плавающими карточками

Рекомендация для альфа-версии. Карточка управляется мышью без активации, а действия с клавиатуры доступны в явно открытом окне Together. Панель показывается только рядом с карточкой под указателем, не перекрывает видео без необходимости. Это дизайн для последующих задач, не заявление о готовой реализации.

## Состояния

Во всех переходах ниже **Н** означает, что окно карточки не должно активироваться. **У** означает явный переход в окно управления, которое может получить фокус. Панель не появляется в click-through, поскольку карточка не получает события мыши. Блокировка фиксирует положение и размер, но не включает click-through. При необходимости состояния блокировки и click-through сохраняются независимо, а диаграмма показывает видимое состояние взаимодействия.

```mermaid
stateDiagram-v2
    [*] --> Normal: создать карточку / Н
    Normal --> Hover: указатель внутри, 250 мс / Н
    Hover --> Normal: уход указателя, 350 мс / Н
    Normal --> Dragging: нажатие и движение по телу без ожидания панели / Н
    Normal --> Resizing: перетаскивание края или угла без ожидания панели / Н
    Hover --> Dragging: нажатие и движение по телу / Н
    Hover --> Resizing: перетаскивание края или угла / Н
    Dragging --> Hover: отпустить / Н
    Resizing --> Hover: отпустить / Н
    Dragging --> Normal: отмена или потеря захвата / Н
    Resizing --> Normal: отмена или потеря захвата / Н
    Normal --> Locked: команда блокировки / Н
    Hover --> Locked: кнопка блокировки / Н
    Locked --> Hover: разблокировать на панели / Н
    Locked --> Normal: разблокировать в управлении / У
    Normal --> ClickThrough: клавиша или трей, выход доступен / Н
    Hover --> ClickThrough: клавиша или трей, выход доступен / Н
    Locked --> ClickThrough: клавиша или трей, выход доступен / Н
    ClickThrough --> Normal: клавиша или трей, ранее не заблокирована / Н
    ClickThrough --> Locked: клавиша или трей, ранее заблокирована / Н
    Normal --> Hidden: скрыть карточки / Н
    Hover --> Hidden: скрыть карточки / Н
    Locked --> Hidden: скрыть карточки / Н
    ClickThrough --> Hidden: скрыть карточки / Н
    Dragging --> Hidden: скрыть или сбой, отменить жест / Н
    Resizing --> Hidden: скрыть или сбой, отменить жест / Н
    Hidden --> Normal: показать, ранее обычная / Н
    Hidden --> Locked: показать, ранее заблокирована / Н
    Hidden --> ClickThrough: показать, режим активен и выход доступен / Н
    Normal --> Control: открыть управление / У
    Hover --> Control: открыть управление / У
    Locked --> Control: открыть управление / У
    ClickThrough --> Control: открыть управление / У
    Hidden --> Control: открыть управление / У
    Control --> Normal: закрыть управление, обычная / Н
    Control --> Locked: закрыть управление, заблокирована / Н
    Control --> ClickThrough: закрыть управление, режим активен / Н
    Control --> Hidden: закрыть управление, карточки скрыты / Н
```

При горячей клавише click-through во время drag или resize сначала отменить жест, освободить захват указателя и вернуть последнюю подтверждённую геометрию, затем перейти в ClickThrough, если выход доступен. При отказе регистрации вход в этот режим запрещён. Потеря источника скрывает карточку из любого состояния и требует повторного выбора источника. При возврате с панели управления режим определяется сохранённым состоянием, а не самопроизвольным включением сквозных кликов.

Hover-панель показывать через 250 мс после входа, скрывать через 350 мс после выхода из объединённой области карточки и панели. Размещать у ближайшего доступного края внутри рабочей области монитора, при нехватке места сдвигать вдоль края. Не прятать её во время нажатия или перетаскивания. Задержки — предложение, требуют проверки. Ручки и подписи доступны без опоры только на цвет. Блокировка оставляет доступной кнопку разблокировки. Граница карточки показывает режим при наведении, а состояние click-through и действующая клавиша постоянно доступны в трее и окне управления, поскольку hover недоступен.

Тело перетаскивает карточку, края и углы меняют размер. При включённой фиксации пропорций противоположная сторона или угол закреплены, минимальный размер соблюдается на обеих осях. `Esc` отменяет жест только там, где его может получить окно управления, без обещания глобальной клавиши. В [PR #47](https://github.com/punyzxc/together/pull/47) проверены коды hit-test, стили и `MA_NOACTIVATE`, но реальная доставка мыши и мультимонитор не проверены. [Microsoft](https://learn.microsoft.com/en-us/windows/win32/inputdev/about-mouse-input) описывает `MA_NOACTIVATE` как сохранение нажатия без активации. `WS_EX_NOACTIVATE` и этот ответ — часть проектного требования, а не доказательство всех сценариев ввода.

[#101](https://github.com/punyzxc/together/issues/101) отдельно отслеживает внешние области круга и сердца. `HTTRANSPARENT` документирует дальнейший hit-test окон того же потока, поэтому доставка клика другому процессу пока не доказана. Нельзя обещать, что прозрачный угол пропускает клик в плеер, до отдельного теста и исправления. [WM_NCHITTEST](https://learn.microsoft.com/en-us/windows/win32/inputdev/wm-nchittest).

## Горячие клавиши и выход

Проверенные значения по коду настроек [PR #60](https://github.com/punyzxc/together/pull/60) и его описанию:

| Клавиша | Действие | Оценка конфликта |
| --- | --- | --- |
| Ctrl+Alt+C | Переключить click-through, включая выход | Нет точного совпадения в проверенных списках Chrome, YouTube и Discord. Возможны пользовательские и системные назначения. |
| Ctrl+Alt+H | Скрыть или показать карточки | Нет точного совпадения в тех же списках. Не является гарантией совместимости всех плееров. |
| Ctrl+Alt+T | Открыть окно управления | Отличается от Ctrl+T и Ctrl+Shift+T в Chrome, но пользовательские привязки возможны. |
| Ctrl+Alt+Shift+C | Резервный выход из click-through при отказе основной | Более длинная комбинация не гарантирует свободу. Показать фактически зарегистрированную клавишу. |

Источники сравнений — [Chrome](https://support.google.com/chrome/answer/157179?hl=en), [YouTube](https://support.google.com/youtube/answer/7631406?hl=en), [Discord](https://support.discord.com/hc/en-us/articles/31232432266647-Discord-Commands-Shortcuts-and-Navigation-Guide) и [Clipchamp](https://support.microsoft.com/en-us/clipchamp/stream-pages/using-video-player-settings-to-control-playback-experience). YouTube использует K и Space для воспроизведения, Clipchamp — Alt+K, Chrome — Ctrl+T. Discord также позволяет собственные привязки. Проверка списков не обнаруживает все конфликты, в том числе AltGr на некоторых раскладках и сторонние программы. Глобальная регистрация может перехватить сочетание у активного приложения, даже если оно не зарегистрировало глобальную клавишу. [RegisterHotKey](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey).

При отказе основной регистрации предложить запасную, показать действующий результат и позволить выбрать другую комбинацию. Если обе регистрации не удались или выход потерян, выключить и запретить click-through, сообщить причину и предложить настройку клавиши. Трей и окно управления дают дополнительный выход, но не заменяют обязательную рабочую клавишу. Удержание модификатора как временный выход — пока идея, не гарантия и не альтернатива регистрации, так как click-through не получает события мыши, а глобальное отслеживание клавиш требует отдельной оценки и тестов. Старый `Ctrl+Shift+X` в `docs/CONCEPT.md` относится к прототипу, не к настройкам PR #60.

[#107](https://github.com/punyzxc/together/pull/107) описывает предлагаемый независимый маршрут при зависании. В текущем PR #60 системный поток передаёт событие потребителю, а в PR #47 окно и рендер разделяют поток. Поэтому регистрация не доказывает выход при зависшем UI или render. До реализации и проверки watchdog и независимого маршрута обещать только штатный выход при работающих потоках.

## Группы, экраны и доступность

Группа из двух карточек перемещается за тело любой участницы с постоянным взаимным смещением. Группировка и разгруппировка — явные действия, изменение размера одной карточки не меняет другую. При перетаскивании показывать одну тонкую линию привязки к рабочей области или другой карточке, без перемещения соседних окон. Радиус привязки и гистерезис задать в логических единицах, например 8 и 12 DIP, и проверить на разных DPI. [PR #71](https://github.com/punyzxc/together/pull/71) подтверждает алгоритмы раскладки и тесты DPI, но не реализацию интерактивной привязки или группового drag.

При переносе через границу мониторов сохранить положение курсора относительно точки захвата, пересчитать физические размеры и пороги для DPI целевого монитора и не применять накопленное округление к исходной геометрии. При отключении монитора или потере карточки команда «Вернуть карточки на экран» переносит хотя бы доступную часть каждой карточки в рабочую область текущего монитора с учётом группы. Геометрию сохранять только после завершения операции. Поведение и плавность перехода требуют проверки.

Если карточка закрывает элементы плеера, пользователь может временно скрыть все карточки через Ctrl+Alt+H или переместить их, а затем вернуть. Не перемещать их автоматически при появлении контролов другого приложения. Пользователь клавиатуры открывает Together явным действием, выбирает карточку или группу по имени-плейсхолдеру и использует доступные кнопки перемещения, размера, блокировки, скрытия и восстановления. Это действие может активировать окно управления, сами карточки — нет. Нужны доступные имена, состояние, видимый фокус и управление без мыши. При системной настройке сокращения анимаций показывать панель и привязку без движения и затухания. [Windows accessibility animation settings](https://learn.microsoft.com/en-us/windows/apps/design/accessibility/accessible-animations).

## Проверка

Off-screen тесты собственных non-activating окон проверяют немедленное начало drag и resize до истечения 250 мс, отмену активного жеста и освобождение захвата указателя при горячей клавише, сохранение foreground, переходы, таймеры через управляемые часы, ограничения пропорций, геометрию группы и DPI, отказ регистрации и вызов восстановления. Проверять сохранение foreground на синтетическом собственном окне. Не запускать Discord, плеер, глобальную инъекцию ввода или реальные пользовательские окна. Физическая доставка мыши другому процессу, активирование окна управления, реальный мультимонитор и зависания остаются неподтверждёнными. Для #101 требуется отдельный согласованный изолированный тест двух синтетических процессов с реальным действием владельца, а не подмена `WM_NCHITTEST` доказательством доставки. Для #107 требуется синтетическое зависание UI и render с проверкой независимого пути, как описано в R-18.

## Предлагаемые критерии для #22

- Given a normal card before the hover delay expires, when the user starts dragging its body or resizing its edge, then the gesture starts immediately without activating the card.
- Given a drag or resize is active, when the click-through hotkey is received, then pointer capture is released, the gesture is cancelled and the last confirmed geometry is restored before click-through is enabled.

- Given an unlocked card and a pointer entering it, when the pointer remains for 250 ms, then its toolbar appears within the monitor work area without activating the card or changing the foreground window.
- Given the toolbar is visible, when the pointer leaves the combined card and toolbar area for 350 ms, then the toolbar hides unless an interaction is in progress; reduced-motion settings remove its transition animation.
- Given click-through is active, when the user inspects the tray or control window, then the state and the actually registered exit shortcut are visible; if neither exit shortcut can be registered, click-through cannot be enabled.
- Given a circular or heart-shaped card, when the transparent region is tested over a separate-process synthetic target, then delivery is reported as unverified until #101 is resolved and covered by an isolated owner-driven test.

## Предлагаемые критерии для #52

- Given two explicitly grouped unlocked cards, when either card is dragged, then both move by the same displacement and retain their relative positions without activating a card.
- Given a group drag approaches a snap target, when the snap threshold is crossed and later exited, then one non-interactive guide reflects the snapped state and hysteresis prevents flicker.
- Given a group crosses monitors with different DPI or a monitor is disconnected, when the gesture completes or the user selects restore, then group offsets remain consistent and accessible card regions are placed in an available work area.
- Given a group drag is cancelled or interrupted, when the interaction ends, then the last confirmed geometry is restored and no partial group position is saved.
