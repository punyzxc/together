# Together — тексты интерфейса (copy deck, ru/en)

Единый источник всех строк, которые видит пользователь. Приложение (#11), i18n (#28) и протокол теста в звонке (#8) берут формулировки отсюда. Ошибки и состояния-сбои — в [errors.md](errors.md); там тот же формат строк, а ключи `error.*` не повторяются здесь.

Источник экранов: design/v2 из PR #46 (D-10). Где код или задачи расходятся с макетом, решение записано в разделе «Расхождения».

## Тон

- Спокойно и коротко. Одна мысль на строку. Без восклицательных знаков.
- Без вины пользователя: не «вы ошиблись», а что случилось и что сделать.
- Без жаргона в основном тексте: «окно звонка», «камеры», «карточки», «пропускать клики», а не WGC, GPU, DRM, click-through, FPS.
- Без маркетинга: никаких превосходных степеней («лучший», «революционный», amazing, best).
- Обращение на «вы» со строчной буквы. «Вы» с заглавной — только в начале фразы и как подпись своей карточки.
- Только плейсхолдеры вместо людей: «Участник 1», «Вы». Никаких заголовков окон, имён, путей к файлам пользователя. Папка настроек называется `%APPDATA%\Together`.
- Together в тексте всегда латиницей и не склоняется. Источник звонка — через `{app}` (Discord, позже Telegram и браузер); онбординг называет Discord прямо, потому что он первый.
- Английский — тот же смысл, не дословный перевод; sentence case.

## Формат строки

Каждая строка — ряд таблицы: `| \`ключ\` | вид | ru | en |`. Ключи на английском, точки разделяют экран, блок и элемент. Ключ не бывает одновременно строкой и префиксом других ключей (для вложенных ресурсов i18n, #28): у группы строка называется `.title`, `.label` или `.desc`. В тексте нет символа `|`. Длина считается в символах Unicode после подстановки самого длинного значения плейсхолдера. Проверка: `node --test tests/acceptance/ux-copy.test.mjs`.

### Бюджет длины

| вид | максимум | что входит |
|---|---|---|
| `button` | 24 | кнопки, ссылки-действия |
| `badge` | 24 | статусы, короткие метки на карточке |
| `menu` | 32 | пункты меню, подсказки к иконкам панели |
| `label` | 40 | названия настроек, полей, вариантов, навигация |
| `title` | 40 | заголовки экранов, секций, баннеров, диалогов |
| `body` | 140 | пояснения, описания, тексты баннеров и уведомлений |

### Плейсхолдеры (самое длинное значение для проверки)

| плейсхолдер | самое длинное значение | смысл |
|---|---|---|
| `{app}` | `Telegram` | название источника звонка: Discord, Telegram, Браузер |
| `{hotkey}` | `Ctrl+Alt+Shift+C` | сочетание клавиш в формате контракта настроек |
| `{fallback}` | `Ctrl+Alt+Shift+C` | запасное сочетание для выхода из «Пропускать клики» |
| `{count}` | `12` | число камер или областей |
| `{fps}` | `60` | кадров в секунду |
| `{n}` | `12` | номер участника или монитора |
| `{percent}` | `100` | процент |
| `{step}` | `5` | номер шага |
| `{total}` | `5` | всего шагов |
| `{version}` | `0.10.100` | версия приложения |

Сочетания по умолчанию (контракт настроек, PR #60): пропускать клики `Ctrl+Alt+C`, показать или скрыть карточки `Ctrl+Alt+H`, открыть Together `Ctrl+Alt+T`, запасной выход из «Пропускать клики» `Ctrl+Alt+Shift+C`. В строках сочетания не пишутся буквально — только `{hotkey}` и `{fallback}`.

## Общие кнопки

| ключ | вид | ru | en |
|---|---|---|---|
| `common.cancel` | button | Отмена | Cancel |
| `common.save` | button | Сохранить | Save |
| `common.reset` | button | Сбросить | Reset |
| `common.close` | button | Закрыть | Close |
| `common.change` | button | Изменить | Change |
| `common.done` | button | Готово | Done |
| `common.back` | button | Назад | Back |
| `common.next` | button | Далее | Next |
| `common.skip` | button | Пропустить | Skip |
| `common.got_it` | button | Понятно | Got it |

## Оболочка и навигация

| ключ | вид | ru | en |
|---|---|---|---|
| `app.name` | label | Together | Together |
| `shell.nav.home` | label | Главная | Home |
| `shell.nav.sources` | label | Источники | Sources |
| `shell.nav.appearance` | label | Оформление | Appearance |
| `shell.nav.layouts` | label | Раскладки | Layouts |
| `shell.nav.settings` | label | Настройки | Settings |
| `shell.nav.about` | label | О программе | About |
| `shell.source.none` | label | Источник не выбран | No source selected |
| `shell.source.current` | label | {app} — звонок | {app} call |

## Статусы

| ключ | вид | ru | en |
|---|---|---|---|
| `status.idle` | badge | Не подключено | Not connected |
| `status.searching` | badge | Поиск… | Searching… |
| `status.connecting` | badge | Подключаем… | Connecting… |
| `status.live` | badge | Идёт показ | Live |
| `status.paused` | badge | На паузе | Paused |
| `status.lost` | badge | Окно закрыто | Window closed |
| `status.review` | badge | Нужна проверка | Needs a check |
| `status.blank` | badge | Нет изображения | No picture |
| `status.stale` | badge | Видео не обновляется | Video not updating |

## Первый запуск

Показывается при первом запуске и из «Как это работает». Экран приветствия и пять шагов (`{total}` = 5, приветствие не считается); любой шаг можно пропустить. Шаги — предложение этого документа: в design/v2 их нет.

| ключ | вид | ru | en |
|---|---|---|---|
| `onboarding.progress` | label | Шаг {step} из {total} | Step {step} of {total} |
| `onboarding.welcome.title` | title | Together рядом со звонком | Together sits next to your call |
| `onboarding.welcome.body` | body | Together берёт камеры из окна звонка и показывает их отдельными карточками поверх других окон. | Together takes the cameras from your call window and shows them as separate cards on top of other windows. |
| `onboarding.welcome.action` | button | Начать | Get started |
| `onboarding.call.title` | title | Откройте звонок | Open your call |
| `onboarding.call.body` | body | Начните звонок в Discord или подключитесь к нему. Together ничего не меняет в самом звонке. | Start or join a call in Discord. Together changes nothing in the call itself. |
| `onboarding.source.title` | title | Выберите окно звонка | Choose the call window |
| `onboarding.source.body` | body | Together показывает только то окно, которое вы выберете. Кадры не сохраняются и никуда не отправляются. | Together shows only the window you choose. Frames are not saved and never leave this computer. |
| `onboarding.source.action` | button | Выбрать окно звонка | Choose call window |
| `onboarding.regions.title` | title | Проверьте камеры | Check the cameras |
| `onboarding.regions.body` | body | Together сам найдёт камеры участников. Если рамка легла неточно, поправьте её мышью. | Together finds the participants' cameras. If a frame is off, adjust it with the mouse. |
| `onboarding.cards.title` | title | Расставьте карточки | Place the cards |
| `onboarding.cards.body` | body | Перетащите карточки куда удобно, например поверх фильма. Оформление можно сменить в любой момент. | Drag the cards wherever you like, for example over a movie. You can change their look at any time. |
| `onboarding.tray.title` | title | Together работает в трее | Together keeps running in the tray |
| `onboarding.tray.body` | body | Если закрыть окно, Together останется в трее, а карточки — на экране. Открыть окно: {hotkey}. | Closing the window keeps Together in the tray and the cards on screen. To open the window, press {hotkey}. |
| `onboarding.finish` | button | Готово | Done |

## Главная

| ключ | вид | ru | en |
|---|---|---|---|
| `home.title` | title | Главная | Home |
| `home.empty.title` | title | Подключите окно звонка | Connect a call window |
| `home.empty.body` | body | Откройте звонок в Discord и выберите его окно. Together покажет камеры участников отдельными карточками поверх других окон. | Open a call in Discord and choose its window. Together shows each participant's camera as a separate card on top of other windows. |
| `home.empty.action` | button | Выбрать окно звонка | Choose call window |
| `home.empty.how` | button | Как это работает | How it works |
| `home.empty.privacy` | body | Захват начнётся только после вашего выбора. Кадры не сохраняются и никуда не отправляются. | Capture starts only after you choose a window. Frames are not saved and never leave this computer. |
| `home.how.body` | body | Каждая камера становится отдельной карточкой на рабочем столе. | Each camera becomes its own card on the desktop. |
| `home.searching.title` | title | Ищем окна звонков | Looking for call windows |
| `home.live.summary` | label | Найдено камер: {count} · {fps} кадров/с | Cameras found: {count} · {fps} frames/s |
| `home.paused.summary` | label | Найдено камер: {count} · кадры не поступают | Cameras found: {count} · no new frames |
| `home.lowconf.summary` | label | Областей: {count} · уверенность низкая | Areas: {count} · low confidence |
| `home.lost.summary` | label | Окно больше недоступно | Window is no longer available |
| `home.reconnect.title` | title | Окно звонка снова открыто | The call window is back |
| `home.reconnect.body` | body | Подключить его снова? Камеры и оформление останутся прежними. | Connect it again? Cameras and appearance stay as they were. |
| `home.reconnect.action` | button | Подключить | Connect |
| `home.cameras.title` | title | Камеры | Cameras |
| `home.cards.title` | title | Карточки на экране | Cards on screen |
| `home.action.change_source` | button | Сменить источник | Change source |
| `home.action.fix_regions` | button | Исправить области | Fix areas |
| `home.action.add_region` | button | Добавить область | Add area |
| `home.action.select_manually` | button | Выделить вручную | Select manually |
| `home.action.restore_window` | button | Восстановить окно | Restore window |
| `home.layout.title` | title | Раскладка | Layout |
| `home.layout.editor` | button | Редактор | Editor |
| `home.layout.position` | label | Расположение | Position |
| `home.layout.vertical_right` | label | Вертикально, справа | Vertical, right |
| `home.monitor.label` | label | Монитор | Monitor |
| `home.behaviour.title` | title | Поведение | Behavior |
| `home.behaviour.topmost` | label | Поверх всех окон | Always on top |
| `home.behaviour.clickthrough` | label | Пропускать клики | Let clicks through |

## Пропускать клики (подсказка и выход)

В режиме «Пропускать клики» карточки не реагируют на мышь. Выход всегда доступен по сочетанию клавиш, даже если основное сочетание занято (`{fallback}`).

| ключ | вид | ru | en |
|---|---|---|---|
| `clickthrough.banner.title` | title | Карточки пропускают клики | Cards let clicks through |
| `clickthrough.banner.body` | body | Чтобы снова двигать карточки, нажмите {hotkey}. | To move the cards again, press {hotkey}. |
| `clickthrough.exit_hint` | label | {hotkey} — вернуть управление | {hotkey} to take back control |
| `clickthrough.on.toast` | body | Клики проходят сквозь карточки. Вернуть управление: {hotkey}. | Clicks now pass through the cards. To take back control, press {hotkey}. |
| `clickthrough.off.toast` | body | Карточки снова можно двигать. | You can move the cards again. |
| `clickthrough.fallback.toast` | body | Основное сочетание занято. Вернуть управление: {fallback}. | The usual shortcut is taken. To take back control, press {fallback}. |

## Источники

| ключ | вид | ru | en |
|---|---|---|---|
| `sources.title` | title | Источники | Sources |
| `sources.subtitle` | body | Окно звонка, из которого Together берёт камеры. | The call window Together takes the cameras from. |
| `sources.list.title` | title | Окна звонков | Call windows |
| `sources.refresh` | button | Обновить список | Refresh list |
| `sources.pick_other` | button | Выбрать другое окно… | Choose another window… |
| `sources.privacy` | body | Захватывается только выбранное окно. Кадры не сохраняются и не отправляются. | Only the window you choose is captured. Frames are not saved or sent anywhere. |
| `sources.app.discord` | label | Discord | Discord |
| `sources.app.telegram` | label | Telegram | Telegram |
| `sources.app.browser` | label | Браузер | Browser |
| `sources.item.call` | label | {app} — звонок | {app} call |
| `sources.item.no_call` | label | Главное окно, звонка нет | Main window, no call |
| `sources.item.unsupported` | label | Пока не поддерживается | Not supported yet |
| `sources.item.cameras` | label | Найдено камер: {count} | Cameras found: {count} |
| `sources.item.confidence_high` | label | Камер: {count} · уверенность высокая | Cameras: {count} · high confidence |
| `sources.item.confidence_low` | label | Камер: {count} · уверенность низкая | Cameras: {count} · low confidence |
| `sources.connect` | button | Подключить | Connect |
| `sources.disconnect` | button | Отключить | Disconnect |
| `sources.redetect` | button | Найти камеры заново | Find cameras again |
| `sources.select_manually` | button | Выделить вручную | Select manually |
| `sources.empty.title` | title | Окна звонков не найдены | No call windows found |
| `sources.empty.body` | body | Начните звонок в Discord и нажмите «Обновить список». | Start a call in Discord, then select Refresh list. |
| `sources.names.title` | title | Имена участников | Participant names |
| `sources.names.hint` | body | Подписи видны только вам и хранятся на этом компьютере. | Names are visible only to you and stay on this computer. |
| `sources.names.placeholder` | label | Введите имя | Enter a name |
| `sources.names.first` | label | Имя для первой камеры | Name for the first camera |
| `sources.names.second` | label | Имя для второй камеры | Name for the second camera |
| `sources.region.left` | label | Камера слева | Left camera |
| `sources.region.right` | label | Камера справа | Right camera |

## Области камер (редактор)

| ключ | вид | ru | en |
|---|---|---|---|
| `regions.title` | title | Области камер | Camera areas |
| `regions.hint` | body | Перетащите рамку на камеру участника. Углы рамки меняют её размер. | Drag a frame onto a participant's camera. Drag its corners to resize it. |
| `regions.add` | button | Добавить область | Add area |
| `regions.remove` | button | Убрать область | Remove area |
| `regions.save` | button | Сохранить области | Save areas |
| `regions.confidence` | badge | Уверенность {percent}% | Confidence {percent}% |

## Оформление

| ключ | вид | ru | en |
|---|---|---|---|
| `appearance.title` | title | Оформление | Appearance |
| `appearance.subtitle` | body | Видно только на вашем экране. В Discord ничего не меняется. | Visible only on your screen. Nothing changes in Discord. |
| `appearance.target.label` | label | Применить к | Apply to |
| `appearance.target.all` | label | Все карточки | All cards |
| `appearance.preview` | title | Предпросмотр | Preview |
| `appearance.reset` | button | Сбросить | Reset |
| `appearance.style.title` | title | Стиль | Style |
| `appearance.shape.title` | title | Форма | Shape |
| `appearance.shape.rect` | label | Острые углы | Sharp corners |
| `appearance.shape.rounded` | label | Мягкие углы | Soft corners |
| `appearance.shape.square` | label | Квадрат | Square |
| `appearance.shape.circle` | label | Круг | Circle |
| `appearance.shape.oval` | label | Овал | Oval |
| `appearance.shape.heart` | label | Сердце | Heart |
| `appearance.frame.title` | title | Рамка | Frame |
| `appearance.frame.style` | label | Стиль рамки | Frame style |
| `appearance.frame.none` | label | Без рамки | No frame |
| `appearance.frame.thin` | label | Тонкая | Thin |
| `appearance.frame.thick` | label | Толстая | Thick |
| `appearance.frame.double` | label | Двойная | Double |
| `appearance.frame.polaroid` | label | Полароид | Polaroid |
| `appearance.frame.film` | label | Плёнка | Film strip |
| `appearance.frame.minimal` | label | Минимальная | Minimal |
| `appearance.frame.pixel` | label | Pixel | Pixel |
| `appearance.frame.hearts` | label | Сердечки | Hearts |
| `appearance.frame.stars` | label | Звёзды | Stars |
| `appearance.frame.custom` | label | Своя картинка… | Custom image… |
| `appearance.frame.color` | label | Цвет | Color |
| `appearance.frame.width` | label | Толщина рамки | Frame width |
| `appearance.radius` | label | Скругление | Corner radius |
| `appearance.opacity` | label | Прозрачность | Opacity |
| `appearance.padding` | label | Отступ | Padding |
| `appearance.shadow` | label | Тень | Shadow |
| `appearance.decor_scale` | label | Размер украшений | Decoration size |
| `appearance.intensity` | label | Сила эффекта | Effect strength |
| `appearance.image.title` | title | Изображение | Image |
| `appearance.filter.title` | label | Фильтр | Filter |
| `appearance.filter.none` | label | Без фильтра | No filter |
| `appearance.filter.warm` | label | Тёплый | Warm |
| `appearance.filter.cool` | label | Холодный | Cool |
| `appearance.filter.bw` | label | Чёрно-белый | Black and white |
| `appearance.filter.retro` | label | Ретро | Retro |
| `appearance.filter.vhs` | label | Видеокассета | VHS |
| `appearance.filter.soft` | label | Мягкий свет | Soft light |
| `appearance.filter.saturation` | label | Насыщенность | Saturation |
| `appearance.filter.contrast` | label | Контраст | Contrast |
| `appearance.filter.brightness` | label | Яркость | Brightness |

## Раскладки

| ключ | вид | ru | en |
|---|---|---|---|
| `layouts.title` | title | Раскладки | Layouts |
| `layouts.subtitle` | body | Где стоят карточки на экране. Выберите готовую или настройте свою. | Where the cards sit on screen. Pick a preset or make your own. |
| `layouts.preset.vertical` | label | Вертикально | Vertical |
| `layouts.preset.horizontal` | label | Горизонтально | Horizontal |
| `layouts.preset.compact` | label | Компактно | Compact |
| `layouts.preset.free` | label | Свободно | Free |
| `layouts.preset.partner_only` | label | Только собеседник | Other person only |
| `layouts.preset.custom` | label | Своя | Custom |
| `layouts.editor.title` | title | Редактор | Editor |
| `layouts.editor.hint` | body | Перетащите карточки. Изменения сразу видны на экране. | Drag the cards. Changes show on screen right away. |
| `layouts.save_custom` | button | Сохранить как свою | Save as custom |
| `layouts.revert` | button | Вернуть как было | Undo changes |
| `layouts.monitor.label` | label | Монитор | Monitor |
| `layouts.monitor.item` | label | Монитор {n} | Monitor {n} |
| `layouts.monitor.primary` | label | Монитор {n} (основной) | Monitor {n} (main) |
| `layouts.card_size` | label | Размер карточек | Card size |
| `layouts.same_size` | label | Одинаковый размер | Same size |
| `layouts.snap` | label | Привязка к краям | Snap to edges |
| `layouts.margin` | label | Отступ от края | Edge margin |

## Настройки

Настроек микрофона и камеры нет и не будет: Together их не использует.

| ключ | вид | ru | en |
|---|---|---|---|
| `settings.title` | title | Настройки | Settings |
| `settings.launch.title` | title | Запуск | Startup |
| `settings.launch.autostart` | label | Запускать вместе с Windows | Start with Windows |
| `settings.launch.start_minimized` | label | Запускать свёрнутым в трей | Start minimized to the tray |
| `settings.launch.tray_icon` | label | Показывать значок в трее | Show the tray icon |
| `settings.launch.close_to_tray` | label | При закрытии сворачивать в трей | Minimize to the tray on close |
| `settings.cards.title` | title | Карточки | Cards |
| `settings.cards.topmost` | label | Поверх всех окон | Always on top |
| `settings.cards.clickthrough` | label | Пропускать клики | Let clicks through |
| `settings.cards.hover_toolbar.label` | label | Панель при наведении | Toolbar on hover |
| `settings.cards.hover_toolbar.desc` | body | Переместить, закрепить, оформление. | Move, pin, appearance. |
| `settings.cards.pause_minimized.label` | label | Пауза при свёрнутом звонке | Pause when the call is minimized |
| `settings.cards.pause_minimized.desc` | body | Показывать «Пауза», а не последний кадр. | Show Paused instead of the last frame. |
| `settings.performance.title` | title | Производительность | Performance |
| `settings.performance.eco.label` | label | Эко | Eco |
| `settings.performance.eco.desc` | body | 15 кадров/с — меньше всего нагрузки. | 15 frames per second, the lightest load. |
| `settings.performance.balance.label` | label | Баланс | Balanced |
| `settings.performance.balance.desc` | body | 30 кадров/с — подходит почти всегда. | 30 frames per second, right for most cases. |
| `settings.performance.quality.label` | label | Качество | Quality |
| `settings.performance.quality.desc` | body | До 60 кадров/с — плавнее, но выше нагрузка. | Up to 60 frames per second, smoother but heavier. |
| `settings.hotkeys.title` | title | Горячие клавиши | Keyboard shortcuts |
| `settings.hotkeys.clickthrough` | label | Пропускать клики: вкл. и выкл. | Let clicks through on or off |
| `settings.hotkeys.cards` | label | Показать или скрыть карточки | Show or hide cards |
| `settings.hotkeys.open` | label | Открыть Together | Open Together |
| `settings.hotkeys.change` | button | Изменить | Change |
| `settings.hotkeys.default` | button | По умолчанию | Use default |
| `settings.hotkeys.record.title` | title | Нажмите новое сочетание | Press a new shortcut |
| `settings.hotkeys.record.hint` | body | Ctrl, Alt, Shift или Win вместе с буквой, цифрой или клавишей F1–F24. | Ctrl, Alt, Shift or Win together with a letter, a digit or F1–F24. |
| `settings.hotkeys.fallback_note` | body | Выход из «Пропускать клики» работает всегда. Если сочетание занято, сработает {fallback}. | Leaving Let clicks through always works. If the shortcut is taken, use {fallback}. |
| `settings.theme.title` | title | Тема | Theme |
| `settings.theme.system` | label | Как в системе | Use system setting |
| `settings.theme.light` | label | Светлая | Light |
| `settings.theme.dark` | label | Тёмная | Dark |
| `settings.privacy.title` | title | Приватность | Privacy |
| `settings.privacy.capture` | label | Захват только окна, которое вы выбрали | Captures only the window you chose |
| `settings.privacy.frames` | label | Кадры не сохраняются и не уходят в сеть | Frames are not saved or sent online |
| `settings.privacy.local` | body | Без аккаунта и телеметрии; микрофон и камера не используются. | No account and no telemetry; the microphone and camera are never used. |
| `settings.privacy.storage` | body | Настройки хранятся на этом компьютере, в папке %APPDATA%\Together. | Settings stay on this computer, in the %APPDATA%\Together folder. |
| `settings.diagnostics.title` | title | Диагностика | Diagnostics |
| `settings.diagnostics.overlay` | label | Показывать частоту кадров и нагрузку | Show frame rate and load |
| `settings.diagnostics.log.label` | label | Журнал работы | Activity log |
| `settings.diagnostics.log.desc` | body | Без заголовков окон и личных данных. | No window titles or personal data. |
| `settings.diagnostics.open_folder` | button | Открыть папку | Open folder |

## О программе

Slint распространяется по Royalty-free License 2.0: в окне «О программе» обязательна отметка «сделано на Slint» (в реализации — виджет `AboutSlint` из std-widgets или эквивалент со ссылкой на slint.dev).

| ключ | вид | ru | en |
|---|---|---|---|
| `about.title` | title | О программе | About |
| `about.tagline` | body | Discord обеспечивает связь. Together обеспечивает пользовательский опыт. | Discord keeps you connected. Together takes care of the experience. |
| `about.version` | label | Версия {version} | Version {version} |
| `about.local` | body | Together работает на этом компьютере: без аккаунта, своего сервера и телеметрии. | Together runs on this computer: no account, no server of its own, no telemetry. |
| `about.licenses.title` | title | Лицензии | Licenses |
| `about.slint.title` | label | Интерфейс сделан на Slint | Made with Slint |
| `about.slint.license` | label | Royalty-free License 2.0 | Royalty-free License 2.0 |
| `about.inter.title` | label | Шрифт Inter | Inter typeface |
| `about.inter.license` | label | SIL Open Font License 1.1 | SIL Open Font License 1.1 |
| `about.lucide.title` | label | Иконки Lucide | Lucide icons |
| `about.lucide.license` | label | ISC; иконки из Feather — MIT | ISC; icons from Feather under MIT |

## Карточка: панель при наведении

Панель появляется над карточкой через ~150 мс наведения и не забирает фокус. Подписи — подсказки к иконкам.

| ключ | вид | ru | en |
|---|---|---|---|
| `card.toolbar.move` | menu | Переместить | Move |
| `card.toolbar.pin` | menu | Закрепить на месте | Lock in place |
| `card.toolbar.unpin` | menu | Открепить | Unlock |
| `card.toolbar.appearance` | menu | Оформление | Appearance |
| `card.toolbar.more` | menu | Ещё | More |

## Карточка: контекстное меню

| ключ | вид | ru | en |
|---|---|---|---|
| `card.menu.size.title` | menu | Размер | Size |
| `card.menu.size.small` | menu | Маленький | Small |
| `card.menu.size.medium` | menu | Средний | Medium |
| `card.menu.size.large` | menu | Большой | Large |
| `card.menu.size.original` | menu | Как в звонке | Same as in the call |
| `card.menu.shape` | menu | Форма | Shape |
| `card.menu.frame` | menu | Рамка | Frame |
| `card.menu.opacity.title` | menu | Прозрачность | Opacity |
| `card.menu.opacity.value` | menu | {percent}% | {percent}% |
| `card.menu.position.title` | menu | Положение и масштаб | Position and zoom |
| `card.menu.position.top_left` | menu | В левый верхний угол | Top left corner |
| `card.menu.position.top_right` | menu | В правый верхний угол | Top right corner |
| `card.menu.position.bottom_left` | menu | В левый нижний угол | Bottom left corner |
| `card.menu.position.bottom_right` | menu | В правый нижний угол | Bottom right corner |
| `card.menu.position.monitor` | menu | На монитор {n} | Move to monitor {n} |
| `card.menu.zoom.in` | menu | Приблизить | Zoom in |
| `card.menu.zoom.out` | menu | Отдалить | Zoom out |
| `card.menu.zoom.reset` | menu | Сбросить масштаб | Reset zoom |
| `card.menu.behaviour` | menu | Поведение | Behavior |
| `card.menu.topmost` | menu | Поверх всех окон | Always on top |
| `card.menu.lock` | menu | Закрепить на месте | Lock in place |
| `card.menu.clickthrough` | menu | Пропускать клики | Let clicks through |
| `card.menu.hide` | menu | Скрыть карточку | Hide card |
| `card.menu.remove` | menu | Убрать карточку | Remove card |
| `card.remove.title` | title | Убрать карточку? | Remove this card? |
| `card.remove.body` | body | Карточка исчезнет с экрана. Вернуть её можно на Главной через «Добавить область». | The card leaves the screen. To bring it back, use Add area on Home. |
| `card.remove.confirm` | button | Убрать | Remove |
| `card.hidden.toast` | body | Карточка скрыта. Показать снова можно из трея или с Главной. | Card hidden. Show it again from the tray or from Home. |

## Карточка: подписи и состояния на самой карточке

| ключ | вид | ru | en |
|---|---|---|---|
| `card.label.self` | badge | Вы | You |
| `card.label.participant` | badge | Участник {n} | Participant {n} |
| `card.state.paused` | badge | Пауза | Paused |
| `card.state.lost` | badge | Окно закрыто | Window closed |
| `card.state.blank` | badge | Нет изображения | No picture |
| `card.state.stale` | badge | Видео не обновляется | Video not updating |

## Трей

| ключ | вид | ru | en |
|---|---|---|---|
| `tray.tooltip.idle` | menu | Together | Together |
| `tray.tooltip.live` | menu | Together — идёт показ | Together: live |
| `tray.tooltip.paused` | menu | Together — на паузе | Together: paused |
| `tray.open` | menu | Открыть Together | Open Together |
| `tray.cards` | menu | Показать или скрыть карточки | Show or hide cards |
| `tray.clickthrough` | menu | Пропускать клики | Let clicks through |
| `tray.exit` | menu | Выход | Exit |
| `tray.minimized.toast` | body | Together работает в трее. Карточки остаются на экране. | Together is still running in the tray. The cards stay on screen. |

## Расхождения (решение этого документа)

| что | макет D-10 (PR #46) | код или задача | решение |
|---|---|---|---|
| сочетания клавиш | пропускать клики `Ctrl+Alt+T`, скрыть карточки `Ctrl+Alt+O` | контракт настроек PR #60: `Ctrl+Alt+C`, `Ctrl+Alt+H`, открыть окно `Ctrl+Alt+T` | правда — контракт; в строках только `{hotkey}`; макет поправить при реализации #11 |
| пункт трея | «Пропускать клики», «Показать или скрыть карточки» | PR #60: «Сквозные клики», «Показать/скрыть карточки» | ключи `tray.clickthrough`, `tray.cards` — формулировки макета, без жаргона |
| кнопка при свёрнутом окне | «Восстановить окно» | #25: «Развернуть окно звонка» | `home.action.restore_window` — «Восстановить окно» (короче, совпадает с PRODUCT.md) |
| уровень производительности | «Баланс» | — | en `Balanced` |
| кнопка «Закрепить» на панели карточки | иконка pin, состояние «включено» | #22: смысл не описан | «Закрепить на месте» — карточку нельзя случайно сдвинуть; «Поверх всех окон» — отдельный пункт меню. Открытый вопрос к #22 |
| пункт трея «Выход» | — | PR #60: «Выход» | оставить «Выход» (как в меню Windows), en `Exit` |
| диагностика | «Показывать FPS и нагрузку» | — | «Показывать частоту кадров и нагрузку»: без аббревиатуры |
| сводка на Главной | «Найдено областей: 2 · уверенность низкая» | — | «Областей: {count} · уверенность низкая»: полная фраза длиннее 40 символов при двузначном числе |
