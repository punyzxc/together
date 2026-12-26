<p align="center">
  <img src="docs/images/cover.png" alt="Together: камеры из звонка поверх игры и кино" width="100%">
</p>

# Together

<p>
  <a href="LICENSE"><img src=".github/badges/license.svg" height="32" alt="license: MIT"></a>
  <a href="rust-toolchain.toml"><img src=".github/badges/rust.svg" height="32" alt="Rust: stable"></a>
  <a href="#together"><img src=".github/badges/windows.svg" height="32" alt="Windows: 11"></a>
  <a href="#english"><img src=".github/badges/spark.svg" height="32" alt="status: alpha"></a>
</p>

Камеры собеседников из звонка в Discord поверх игры, фильма или любых других окон. Маленькая программа для Windows 11, написанная на Rust.

[English](#english)

## Что она делает

Вы созвонились, включили камеры и открыли фильм. Окно звонка пропало за ним. Together находит звонок, находит в нём камеры и показывает каждого отдельной карточкой поверх всего остального. Карточку можно перетащить, изменить колесом мыши, сделать круглой или сердечком, украсить бантом, а на лицо надеть маску.

Настройка одна: нажать «Показать мою камеру» или «Найти звонок». Дальше программа сама ждёт звонка и сама убирает карточки, когда он закончился.

<p align="center"><img src="docs/images/window.png" alt="Окно программы: начало, звонок в светлой и тёмной теме" width="900"></p>

<p align="center"><img src="docs/images/looks.png" alt="Объёмные маски на манекене: поворачиваются с головой и темнеют вместе с лицом" width="900"></p>

- Фильм или игра на весь экран не останавливают карточки. Обычно Discord перестаёт показывать видео, когда его окно закрыто; Together один раз спрашивает разрешения и дальше запускает Discord с параметром, который это отключает. Файлы и настройки Discord не меняются, чужие окна программа не двигает.
- Сначала ищется человек, потом рамка вокруг него, поэтому камера находится и в тёмной комнате, а приглашения, демонстрации экрана и фотографии карточку не получают. Если не вышло, камеру можно обвести на снимке звонка.
- Маски объёмные: поворачиваются вместе с головой, прячутся за ней и освещены так же, как лицо. Программа следит за 478 точками лица своим движком на Rust.
- Человек сохраняет свою карточку, место и маску, даже если звонок перестроил плитки.
- Режим «пропускать клики», чтобы карточки не мешали в игре. Выход всегда есть: <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>C</kbd>.
- Карточки не заходят на субтитры и не попадают в демонстрацию экрана.
- Светлая и тёмная темы, русский и английский языки.

## Приватность

Together смотрит только на окно звонка и только после вашего нажатия или согласия. Кадры не записываются на диск и никуда не отправляются. Вашу камеру программа открывает, только если вы включили «Свою камеру», и только пока вы на экране или вас смотрит звонок: картинка с маской уходит в ту программу, где вы выбрали камеру «Together». Если вы позвали друга, ваше видео идёт ему напрямую и зашифровано; когда сеть не даёт соединиться прямо, оно проходит через общий сервер iroh, который его не видит. Микрофон не нужен, аккаунта, своего сервера и телеметрии нет. Программа не меняет Discord и не использует его закрытые интерфейсы; с вашего согласия она может его перезапустить.

## Сколько это стоит компьютеру

| | Измерено |
|---|---|
| Запуск до появления окна | 0,4–0,5 с |
| Окно закрыто, программа ждёт звонка | 0 % процессора, 38–49 МБ памяти (своей около 9 МБ, остальное библиотеки Windows) |
| Две карточки по 30 кадров в секунду | добавляют 0,1–0,3 % процессора и 34 МБ |
| Два человека в 3D-масках | добавляют около 1 % процессора, когда сидят спокойно, и до 3 %, когда всё время двигаются; около 100 МБ; видеокарта занята меньше чем на 1 % мощности |
| Десять минут звонка с масками | собственная память программы не выросла |
| Сбой внутри программы | карточки сами возвращаются за 1–3 секунды |
| Размер программы | 21 МБ, один файл |

Процент считается от всего процессора. Замеры сделаны на одном компьютере с имитацией звонка 1280 × 720; повторить: `cargo test --release -p together --test load -- --ignored --nocapture`. Процессор в простое работает на пониженной частоте, поэтому доли скорее завышены.

Как это достигнуто: кадры не покидают видеокарту, один захват обслуживает все карточки, лица ищутся только у тех, на ком маска, а закрытое окно ничего не рисует.

## Как устроено

```mermaid
flowchart LR
  call["Окно звонка"] -->|Windows Graphics Capture| cap["Захват<br/>together-capture"]
  cap -->|кадр на видеокарте| cards["Карточки<br/>together-overlay"]
  cap -->|уменьшенный снимок| find["Поиск камер и лиц<br/>together-detect"]
  find --> pilot["Автопилот<br/>app/src/pilot.rs"]
  pilot --> cards
  ui["Окно, трей, клавиши<br/>Slint"] <-->|команды и события| pilot
```

| Часть | За что отвечает |
|---|---|
| `crates/together-capture` | находит окна, захватывает одно из них, замечает замершее видео |
| `crates/together-detect` | находит плитки камер по картинке; ищет лица своей реализацией сети YuNet, без сторонней библиотеки |
| `crates/together-camera` | камера «Together» для Discord и других программ: маску видят все в звонке ([ADR-0009](docs/adr/0009-direct-cameras.md)) |
| `crates/together-link` | связь с другом: приглашение, прямое зашифрованное соединение (iroh), H.264 видеокартой |
| `crates/together-overlay` | рисует карточки: формы, тень, украшения, маски (Direct3D 11, DirectComposition) |
| `crates/together-system` | настройки, трей, горячие клавиши, автозапуск, один экземпляр |
| `app` | автопилот и окно на Slint |

Автопилот живёт в отдельном потоке, поэтому окно никогда не ждёт захвата. Он сам переживает закрытие и сворачивание звонка, новое окно, перестановку плиток и перезапуск драйвера видеокарты.

## Собрать и проверить

```
cargo build --release -p together
cargo test --workspace
```

Нужны Windows 11 и стабильный Rust. Готовая программа: `target/release/Together.exe`, установка не требуется.

Тесты не трогают экран: они открывают ненастоящее окно звонка за его пределами и проходят с ним весь путь от поиска до «положили трубку».

## Что пока не проверено

- Сейчас это альфа. На настоящем Discord проверено, что окно и камера находятся, а под другими окнами видео продолжается. На живой камере в тёмной комнате карточка появляется через секунду; маска на живом лице ещё не проверена. Подробно: [журнал проверок](docs/TEST_LOG.md).
- Свёрнутое окно звонка Windows не отдаёт: его нужно оставить открытым, пусть и под другими окнами.
- Игры в исключительном полноэкранном режиме закрывают любые карточки. Помогает «окно без рамки».

Остальное: [известные ограничения](KNOWN_ISSUES.md), [продукт](PRODUCT.md), [архитектура](ARCHITECTURE.md), [дизайн](DESIGN_SYSTEM.md), [как подключиться к работе](JOIN.md).

## Лицензии

Собственный код распространяется по лицензии [MIT](LICENSE). Использованы: [Slint](https://slint.dev) (Royalty-free 2.0), шрифт [Onest](https://github.com/googlefonts/onest) (OFL 1.1), значки [Lucide](https://lucide.dev) (ISC), модель лиц [YuNet](https://github.com/ShiqiYu/YuNet) (BSD-3-Clause). Тексты лицензий: [THIRD_PARTY.txt](app/THIRD_PARTY.txt).

---

## English

Together shows the cameras of a running Discord call on top of a game, a film or any other window. It is a small native Windows 11 program written in Rust.

Press "Show my camera" or "Find the call" once. Together finds the Discord window, finds the people in it (faces first, then the picture around them) and turns each person into a floating card that you can move, resize, reshape and decorate, or put a mask on. From then on it waits for calls by itself and takes the cards away when a call ends.

**Privacy.** Only the call window is captured, after your action or consent. Frames are never saved or sent. Your own camera is only opened if you turned "Own camera" on, and only while you are on the screen or a call watches you: the picture with the mask goes to the program in which you chose the camera "Together". If you invited a friend, your video goes to them directly and encrypted; if the networks do not allow that, it passes a public iroh server that cannot see it. No microphone, no account, no server of our own, no telemetry, no tampering with Discord.

**Cost.**

| | Measured |
|---|---|
| Start to visible window | 0.4–0.5 s |
| Window closed, waiting for a call | 0 % CPU, 38–49 MB of memory (about 9 MB its own, the rest is Windows libraries) |
| Two cards at 30 fps | add 0.1–0.3 % CPU and 34 MB |
| Two people in 3D masks | add about 1 % CPU while they sit still and up to 3 % while they keep moving; about 100 MB; less than 1 % of the graphics card |
| Ten minutes with masks | no growth of the program's own memory |
| A failure inside the program | the cards are back by themselves in 1–3 seconds |
| Program size | 21 MB, one file |

Percent of the whole CPU, one computer, a simulated 1280 × 720 call. The processor was idling at a low clock, so the shares are rather too high.

**How it works.** Windows Graphics Capture delivers frames on the graphics card; one capture feeds all cards (Direct3D 11, DirectComposition). A scaled-down picture goes to our own tile detector and a dependency-free port of the YuNet face network. An autopilot on its own thread ties this together and survives closed and minimized windows, rearranged tiles and graphics driver resets. The control window is Slint with a software renderer.

**Under a film.** Discord normally stops its video once its window is covered. Together asks once and from then on starts Discord with a Chromium option that turns this off. Files and settings of Discord stay as they are, and no foreign window is ever moved.

**Status: alpha.** On a real Discord the window and the camera are found and the video goes on under other windows. A live camera in a dark room got its card within a second. A mask on a live face has not been verified yet; most tests use a simulated call.

Build: `cargo build --release -p together`. Test: `cargo test --workspace`.

License: [MIT](LICENSE). Third-party parts keep their own licenses, see [THIRD_PARTY.txt](app/THIRD_PARTY.txt).
