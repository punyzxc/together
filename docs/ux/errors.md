# Together — каталог ошибок и сбоев (ru/en)

Каждый сбой, о котором узнаёт пользователь: код, заголовок, причина простыми словами и **ровно одно** следующее действие. Формат строк, бюджет длины и плейсхолдеры — как в [copy.md](copy.md).

Правила:

- Причина говорит, что случилось, а не кто виноват. Действия в причине нет: оно одно и стоит в строке `action`.
- Действие выполняется только по нажатию. Together сам не разворачивает и не двигает чужие окна.
- Замороженный кадр никогда не выдаётся за живой: при паузе, потере и «видео не обновляется» карточка показывает состояние, а не последний кадр как живой.
- Защиту контента Together не обходит и не предлагает обойти.
- Технические названия (WGC, устройство GPU, DRM) допустимы только в поле «Когда» для разработчиков, не в текстах для пользователя.
- В тексте и в журнале нет заголовков окон, имён и путей пользователя.

Поля «Когда», «Где», «Действие делает» — требования к реализации, а не описание проверенного поведения. Проверено замерами только то, что помечено «замер T-12» (`tools/capture-bench/RESULTS.md`, PR #43).

Формат раздела: заголовок `## <код> <ключ>`, затем поля для разработчиков («Когда», «Где», «Действие делает») и таблица из трёх строк: `title`, `cause`, `action`.

## TG-E01 capture_unsupported

- Когда: `CaptureError::Unsupported` (захват окон недоступен в этой версии Windows) или выбранное окно нельзя захватить.
- Где: баннер на Главной и в Источниках; карточки не создаются.
- Действие делает: открывает список окон в Источниках.

| ключ | вид | ru | en |
|---|---|---|---|
| `error.capture_unsupported.title` | title | Это окно не получается показать | This window can't be shown |
| `error.capture_unsupported.cause` | body | Windows не даёт Together захватить это окно. Так бывает с некоторыми окнами и в старых версиях Windows. | Windows doesn't let Together capture this window. This happens with some windows and on older Windows versions. |
| `error.capture_unsupported.action` | button | Выбрать другое окно | Choose another window |

## TG-E02 source_paused

- Когда: источник в состоянии Paused — окно звонка свёрнуто (таймаут кадра и `IsIconic`/окно невидимо). Состояние видно в окне и на карточках не позже чем через 1 с (замер T-12: 0.41 с). Автовозобновление, как только окно открыто.
- Где: баннер на Главной; на карточках — затемнение и `card.state.paused`.
- Действие делает: восстанавливает окно звонка только по нажатию пользователя (#25).

| ключ | вид | ru | en |
|---|---|---|---|
| `error.source_paused.title` | title | Окно звонка свёрнуто — показ на паузе | Call window minimized, cards paused |
| `error.source_paused.cause` | body | Windows не передаёт изображение свёрнутых окон. Карточки продолжат сами, как только окно снова откроется. | Windows doesn't share the picture of minimized windows. The cards resume on their own once the window is open again. |
| `error.source_paused.action` | button | Восстановить окно | Restore window |

## TG-E03 source_lost

- Когда: источник в состоянии Lost — окно звонка закрыто (замер T-12: 20–42 мс). Если похожее окно звонка появится снова, Главная предлагает подключиться в один клик (`home.reconnect.*` в copy.md).
- Где: баннер на Главной; на карточках — `card.state.lost`.
- Действие делает: открывает выбор окна звонка в Источниках.

| ключ | вид | ru | en |
|---|---|---|---|
| `error.source_lost.title` | title | Окно звонка закрыто | The call window was closed |
| `error.source_lost.cause` | body | Звонок завершился или его окно закрыли. Когда окно появится снова, Together предложит подключиться. | The call ended or its window was closed. When the window comes back, Together will offer to connect. |
| `error.source_lost.action` | button | Выбрать окно звонка | Choose call window |

## TG-E04 content_blank

- Когда: событие `ContentBlank` (#39): область источника остаётся полностью чёрной дольше 3 с. Снимается событием `ContentOk`. Причина может быть безобидной (камера выключена) или защищённым видео; различить их честно нельзя, поэтому текст называет обе.
- Где: на карточке `card.state.blank` и строка на Главной.
- Действие делает: открывает редактор областей с превью, чтобы проверить, куда смотрит рамка.

| ключ | вид | ru | en |
|---|---|---|---|
| `error.content_blank.title` | title | Нет изображения | No picture |
| `error.content_blank.cause` | body | Камера участника выключена или окно показывает защищённое видео. Защищённое видео Together не показывает. | The participant's camera is off, or the window shows protected video. Together doesn't show protected video. |
| `error.content_blank.action` | button | Проверить области | Check areas |

## TG-E05 gpu_device_lost

- Когда: устройство Direct3D потеряно (сброс драйвера, смена видеокарты, выход из сна) и автоматическое пересоздание не удалось. Требование: одна тихая попытка восстановления до показа ошибки (не реализовано и не проверено).
- Где: баннер на Главной; карточки скрыты до восстановления.
- Действие делает: пересоздаёт устройство и сессию захвата для того же выбранного окна.

| ключ | вид | ru | en |
|---|---|---|---|
| `error.gpu_device_lost.title` | title | Показ карточек прервался | Cards stopped showing |
| `error.gpu_device_lost.cause` | body | Видеокарта перезапустилась, например после обновления или выхода из сна. Звонок это не затронуло. | The graphics card restarted, for example after an update or waking from sleep. Your call is not affected. |
| `error.gpu_device_lost.action` | button | Запустить показ снова | Show cards again |

## TG-E06 hotkey_taken

- Когда: `RegisterHotKey` отказал (`HotkeyFailureKind::Taken`, PR #60). Для «Пропускать клики» сразу работает запасное сочетание `Ctrl+Alt+Shift+C` (`clickthrough.fallback.toast` в copy.md), поэтому выход из режима есть всегда.
- Где: уведомление и отметка у сочетания в Настройках.
- Действие делает: открывает Настройки → Горячие клавиши на этом сочетании в режиме записи.

| ключ | вид | ru | en |
|---|---|---|---|
| `error.hotkey_taken.title` | title | Сочетание клавиш занято | Shortcut already in use |
| `error.hotkey_taken.cause` | body | {hotkey} уже использует другая программа, поэтому Together не может его назначить. | Another app already uses {hotkey}, so Together can't assign it. |
| `error.hotkey_taken.action` | button | Выбрать другое | Choose another |

## TG-E07 settings_corrupt

- Когда: файл настроек не читается или не проходит схему (контракт настроек, раздел «Повреждённый файл»). Файл переименован в `settings.corrupt-<UTC-метка>.json` (не более 5 копий), приложение запущено со значениями по умолчанию.
- Где: уведомление при запуске.
- Действие делает: открывает папку `%APPDATA%\Together` в Проводнике.

| ключ | вид | ru | en |
|---|---|---|---|
| `error.settings_corrupt.title` | title | Настройки сброшены | Settings were reset |
| `error.settings_corrupt.cause` | body | Файл настроек не удалось прочитать. Его копия сохранена, а Together запущен с настройками по умолчанию. | The settings file couldn't be read. A copy was saved, and Together started with default settings. |
| `error.settings_corrupt.action` | button | Открыть папку с копией | Open backup folder |

## TG-E08 second_instance

- Когда: второй запуск Together; он передаёт сигнал первому экземпляру и завершается (PR #60). Первый экземпляр показывает своё окно (PR #60, не влит).
- Где: уведомление в уже открытом окне (предложение; место не согласовано с #11).
- Действие делает: закрывает уведомление.

| ключ | вид | ru | en |
|---|---|---|---|
| `error.second_instance.title` | title | Together уже запущен | Together is already running |
| `error.second_instance.cause` | body | Второй экземпляр не нужен, поэтому открыто окно, которое уже работает. Карточки на месте. | A second copy isn't needed, so the window that was already running is open. Your cards are where they were. |
| `error.second_instance.action` | button | Понятно | Got it |

## TG-E09 monitor_removed

- Когда: монитор, на котором были карточки, отключён (смена конфигурации дисплеев). Требование: карточки переносятся на основной монитор в пределах видимой области (не реализовано и не проверено; текст причины это обещает).
- Где: уведомление.
- Действие делает: открывает Раскладки.

| ключ | вид | ru | en |
|---|---|---|---|
| `error.monitor_removed.title` | title | Монитор отключён | A monitor was disconnected |
| `error.monitor_removed.cause` | body | Карточки с этого монитора перенесены на основной, чтобы их было видно. | Cards from that monitor were moved to the main one so you can see them. |
| `error.monitor_removed.action` | button | Открыть раскладки | Open layouts |

## TG-E10 detection_low_confidence

- Когда: автоопределение плиток камер вернуло уверенность ниже порога (порог задаёт Region Detection; здесь не определён). Ручное выделение — запасной путь.
- Где: баннер на Главной и статус `status.review`.
- Действие делает: открывает редактор областей.

| ключ | вид | ru | en |
|---|---|---|---|
| `error.detection_low_confidence.title` | title | Не удалось уверенно найти камеры | Couldn't find the cameras for sure |
| `error.detection_low_confidence.cause` | body | Together не уверен, где в окне звонка камеры участников. Рамки на превью могут лежать неточно. | Together isn't sure where the participants' cameras are in the call window. The frames in the preview may be off. |
| `error.detection_low_confidence.action` | button | Исправить области | Fix areas |

## TG-E11 source_stale

Предварительно: формулировку и действие уточнить по итогам исследования R-07 (#78).

- Когда: окно звонка видимо и не свёрнуто, но новых кадров нет или содержимое не меняется дольше порога (правило обнаружения — в R-07; статичная плитка с выключенной камерой не должна срабатывать). Обычно окно звонка целиком перекрыто другим окном, например фильмом.
- Где: на карточках `card.state.stale` и баннер на Главной.
- Действие делает: открывает короткую справку со способами, проверенными в R-07 (например, держать окно звонка видимым на втором мониторе или в маленьком отдельном окне звонка).

| ключ | вид | ru | en |
|---|---|---|---|
| `error.source_stale.title` | title | {app} перестал обновлять видео | {app} stopped updating the video |
| `error.source_stale.cause` | body | Окно звонка перекрыто другими окнами, и {app} перестал обновлять видео. Карточки не выдают старый кадр за живой. | The call window is covered by other windows, so {app} stopped updating the video. The cards won't pass an old frame off as live. |
| `error.source_stale.action` | button | Как это исправить | How to fix this |
