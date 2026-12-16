# Together

> Discord обеспечивает связь. Together обеспечивает пользовательский опыт.

[Русский](#русский) | [English](#english)

---

## Русский

### Что это
Together — десктопное приложение для Windows 11. Оно работает рядом с уже идущим звонком (сначала Discord): захватывает окно звонка и превращает плитки камер участников в независимые плавающие карточки, которые можно перетаскивать, менять в размере и оформлять (рамки, формы, фильтры), например поверх фильма.

### Чем Together не является
- Не мессенджер и не собственное приложение для видеозвонков, не замена Discord.
- Нет своего аудио и видео, чатов, аккаунтов, друзей и сервера.
- Не работает с микрофоном и физической камерой и никогда не запрашивает на них доступ.
- Только Windows 11.

### Как это работает
```
Окно звонка (выбираете вы) -> захват окна (Windows Graphics Capture)
  -> поиск плиток камер -> плавающие карточки на рабочем столе
```
Кадры остаются на видеокарте. Сначала вы выбираете окно, потом подтверждаете или поправляете найденные области.

### Приватность
- Захват только окна, явно выбранного пользователем, после явного действия.
- Кадры не пишутся на диск и не уходят в сеть.
- Нет доступа к микрофону и физической камере; нет аккаунта, телеметрии, собственного сервера.
- Нет инъекций в чужие процессы, приватных API и токенов Discord, обхода DRM/защищённого контента.
- Настройки и раскладки хранятся локально (`%APPDATA%\Together`).

### Статус: pre-alpha
Первый тестовый EXE ещё не выпущен. Пока нет (или не проверено):
- готового приложения и установщика;
- стабильного захвата и живых карточек в реальном звонке;
- автоопределения плиток во всех случаях (ручные области — запасной путь);
- захвата свёрнутого окна (Windows не отдаёт кадры; будет состояние «источник приостановлен»);
- защищённых окон, высокого DPI и нескольких мониторов (не проверено);
- Telegram и браузерных звонков.

Подробности: [PRODUCT.md](PRODUCT.md), [ROADMAP.md](ROADMAP.md), [KNOWN_ISSUES.md](KNOWN_ISSUES.md).

### Сборка
Cargo-workspace появится вместе с задачей T-12; до этого команды ниже работать не будут. После этого:
```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p together
```
Если установщик или линкер падает из-за кириллицы в пути проекта, собирайте из ASCII-пути (копия или junction) или в CI.

### Участие в проекте
Работа идёт через задачи GitHub и инструмент `crew`. Начните с [JOIN.md](JOIN.md) и [AGENTS.md](AGENTS.md). Архитектура: [ARCHITECTURE.md](ARCHITECTURE.md).

### Лицензия
Лицензия проекта пока не выбрана.

### Сторонние компоненты
Интерфейс использует Slint по лицензии Slint Royalty-free 2.0; в приложении будет показан AboutSlint.

---

## English

### What it is
Together is a Windows 11 desktop app that works next to a call that is already running (Discord first). It captures the call window and turns participants' camera tiles into independent floating cards that you can drag, resize and style (frames, shapes, filters), for example on top of a movie.

### What it is not
- Not a messenger, not its own video-calling app, not a Discord replacement.
- No own audio or video, chats, accounts, friends or server.
- It does not use the microphone or a physical camera and never asks for access to them.
- Windows 11 only.

### How it works
```
Call window (chosen by you) -> window capture (Windows Graphics Capture)
  -> camera tile detection -> floating cards on the desktop
```
Frames stay on the GPU. You pick the window first, then confirm or adjust the detected regions.

### Privacy
- Only the window explicitly chosen by the user is captured, after an explicit action.
- Frames are never written to disk or sent over the network.
- No access to the microphone or physical camera; no account, telemetry or own server.
- No injection into other processes, no private Discord APIs or tokens, no DRM/protected-content bypass.
- Settings and layouts are stored locally (`%APPDATA%\Together`).

### Status: pre-alpha
The first test EXE has not been released yet. Not available yet (or not verified):
- a finished app and installer;
- stable capture and live cards in a real call;
- tile auto-detection in every case (manual regions are the fallback);
- capture of a minimized window (Windows delivers no frames; a "source paused" state is planned);
- protected windows, high DPI and multi-monitor (not verified);
- Telegram and browser calls.

Details: [PRODUCT.md](PRODUCT.md), [ROADMAP.md](ROADMAP.md), [KNOWN_ISSUES.md](KNOWN_ISSUES.md).

### Build
The Cargo workspace arrives with task T-12; until then the commands below will not work. After that:
```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p together
```
If the installer or linker fails because of Cyrillic characters in the project path, build from an ASCII path (copy or junction) or in CI.

### Contributing
Work is organized as GitHub issues and the `crew` tool. Start with [JOIN.md](JOIN.md) and [AGENTS.md](AGENTS.md). Architecture: [ARCHITECTURE.md](ARCHITECTURE.md).

### License
The project license has not been chosen yet.

### Third-party notice
The UI uses Slint under the Slint Royalty-free 2.0 license; AboutSlint will be shown in the app.
