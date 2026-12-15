# R-29. Локальный журнал и приватность

## Решение

Для первого прототипа предлагается `log` и небольшой типизированный writer. Никакой телеметрии; по умолчанию локальные ограниченные события, экспорт только по действию пользователя. Ни одна библиотека сама не обеспечивает приватность. Ниже — предложение, не реализованная гарантия. Вывод произвольных строк, `Display`/`Debug` ошибок и данных других процессов через logger запрещён; на границе ошибки сопоставляются с закрытым enum, неизвестные — `Other`. Сторонние события по умолчанию отключены, а единственный принимающий sink проверяет схему и отбрасывает неизвестные поля и значения. Нельзя полагаться только на последующее редактирование текста.

## Закрытая схема

Каждая строка содержит только поля из таблицы; отсутствующие необязательные поля опускаются. Все enum ограничены фиксированным списком; строковые значения не принимаются от вызывающего кода. Время предлагается как относительная длительность с запуска, округлённая до секунды и ограниченная сверху; абсолютное время не записывать. Длительности операций — целые миллисекунды с насыщением. Общие поля применимы ко всем модулям.

| Модуль | Разрешённые поля и типы | Запрещено |
| --- | --- | --- |
| Все | `schema` u8; `module`, `event`, `result` закрытые enum; `elapsed_s` u32; `duration_ms` u32; `error` enum TG-E01..E11 или Other | свободный текст, произвольные ошибки, stack trace, заголовки, имена процессов, пути, идентификаторы, HWND, IP, имена людей, содержимое/хэши кадров и пиксели |
| Capture | `event`: start/stop/pause/resume/fail; `result`: ok/fail; `duration_ms` | источник, содержимое и метаданные кадра |
| Detection | `event`: start/complete/fail; `result`: ok/low_confidence/fail; `duration_ms` | области, координаты, изображения, OCR и текст |
| Overlay | `event`: create/hide/show/destroy/device_lost; `result`: ok/fail | координаты, монитор и идентификаторы окон |
| App/system | `event`: start/exit/emergency_exit/hotkey_failed; `result`: ok/fail | сочетание клавиш, аргументы, сообщения ОС |
| Settings | `event`: load/save/reset/fail; `result`: ok/fail | значения настроек, файлы и пути |

Каталог [#61 / PR #96](https://github.com/punyzxc/together/pull/96) задаёт коды: TG-E01 capture_unsupported, E02 source_paused, E03 source_lost, E04 content_blank, E05 gpu_device_lost, E06 hotkey_taken, E07 settings_corrupt, E08 second_instance, E09 monitor_removed, E10 detection_low_confidence, E11 source_stale (предварительный). Это коды UX, не произвольные строки системных ошибок. Доступность и корректная классификация каждого события требуют реализации и тестов.

## Хранение и отчёт

Предлагается структурированный UTF-8 JSON Lines с фиксированной схемой: его легче автоматически проверять, чем свободный текст. Каталог приложения внутри `FOLDERID_LocalAppData` выбирается через Windows known folders ([Microsoft](https://learn.microsoft.com/en-us/windows/win32/shell/knownfolderid)); путь никогда не попадает в запись. Начальные лимиты: два файла по 1 МиБ, ротация при заполнении, удаление старше 7 дней при запуске и ротации. Это предложения, не измеренная политика; проверить атомарность, права доступа и переполнение. При недоступной записи приложение работает без журнала, показывает локальный статус и не повторяет запись в цикле; исключения writer не записываются в тот же writer. Crash и emergency exit делают только best-effort запись фиксированного кода, без panic payload, dump или автоматической отправки; при сбое записи выход не блокируется.

Отчёт #27 строится заново из того же allowlist, а не копированием произвольного файла: версия схемы и приложения из фиксированных данных сборки, агрегированные счётчики по разрешённым кодам и событиям и ограниченные длительности. Пользователь видит точное содержимое перед экспортом, может отменить, затем сам выбирает место; никакой автоматической отправки. Имя и путь экспорта не входят в содержимое. Невозможность экспорта отображается фиксированным сообщением без исходной ошибки.

## Сравнение

Windows release, rustc/cargo 1.100.1, один workspace, стандартный release profile и одинаковые флаги. Локальный writer вызывает `log::info!`; subscriber использует `tracing::info!` с теми же типизированными событием и u32 длительностью. Вывод отличается кавычками форматтера, смысл одинаков. Это отдельные минимальные программы, не оценка размера Together EXE, не сравнение скорости или полной реализации ротации.

| Вариант | EXE, байт | Уникальных normal transitive crates, включая прямые, без собственной программы |
| --- | ---: | ---: |
| baseline | 130 560 | 0 |
| log 0.4.35 + writer | 131 584 | 1 |
| tracing 0.1.45 + tracing-subscriber 0.3.24, default features | 301 568 | 20 |

Офлайн-сборка не нашла subscriber; затем зависимости получены в отдельный Cargo home. По `cargo metadata` log 0.4.35 — MIT OR Apache-2.0, tracing 0.1.45 и tracing-subscriber 0.3.24 — MIT. Среди транзитивных пакетов `unicode-ident 1.0.27` имеет `(MIT OR Apache-2.0) AND Unicode-3.0`; `nu-ansi-term` и `sharded-slab` — MIT. Полный аудит лицензий и уведомлений нужен до поставки. [log](https://docs.rs/crate/log/0.4.35), [tracing](https://docs.rs/crate/tracing/0.1.45), [subscriber](https://docs.rs/crate/tracing-subscriber/0.3.24). Subscriber форматирует события ([документация](https://docs.rs/tracing-subscriber/latest/tracing_subscriber/fmt/index.html)); `log::info!` тоже принимает произвольное форматирование, ни один не обеспечивает типизированную приватность сам по себе.

Относительно baseline прибавка составляет 1 024 и 171 008 байт соответственно; обе меньше ориентира 20 MB, но это не оценка влияния на Together. Baseline печатает константу, два других варианта получают u32 через `black_box`: сравнение приблизительное и включает разницу в работе. Subscriber использует default features и отключает время, ANSI, target и level в настройках форматирования.

Повторение: создать временный каталог с файлами ниже, Python не нужен. Использовать тот же Windows toolchain и default release profile; сохранить получившийся lockfile (для точного совпадения требуются версии из таблицы и исходный lockfile). Точные размеры зависят от toolchain и разрешённых версий.

```toml
# Cargo.toml
[workspace]
members = ["baseline", "logbench", "tracebench"]
resolver = "2"
```

Для каждого из трёх каталогов создать `Cargo.toml` с `[package]`, `name` равным имени каталога, `version = "0.1.0"`, `edition = "2021"`. Дополнить:

```toml
# logbench/Cargo.toml
[dependencies]
log = { version = "0.4", features = ["std"] }
# tracebench/Cargo.toml (отдельный файл)
[dependencies]
tracing = "0.1"
tracing-subscriber = "0.3"
```

```rust
// baseline/src/main.rs
fn main() { println!("event=capture_started duration_ms=42"); }
```

```rust
// logbench/src/main.rs
use log::{Level, LevelFilter, Log, Metadata, Record};
struct Writer;
impl Log for Writer {
    fn enabled(&self, m: &Metadata) -> bool { m.level() <= Level::Info }
    fn log(&self, r: &Record) {
        if self.enabled(r.metadata()) { println!("{}", r.args()); }
    }
    fn flush(&self) {}
}
static WRITER: Writer = Writer;
fn main() {
    log::set_logger(&WRITER).unwrap();
    log::set_max_level(LevelFilter::Info);
    let duration_ms: u32 = std::hint::black_box(42);
    log::info!("event=capture_started duration_ms={}", duration_ms);
}
```

```rust
// tracebench/src/main.rs
fn main() {
    tracing_subscriber::fmt().without_time().with_ansi(false)
        .with_target(false).with_level(false).init();
    let duration_ms: u32 = std::hint::black_box(42);
    tracing::info!(event="capture_started", duration_ms);
}
```

```powershell
# Из корня временного workspace; CARGO_HOME указывает внутрь него.
$env:CARGO_HOME = Join-Path (Get-Location) 'cargo-home'
cargo generate-lockfile
cargo build --release --locked
Get-Item target/release/baseline.exe,target/release/logbench.exe,target/release/tracebench.exe | Select-Object Name,Length
foreach ($p in @('baseline','logbench','tracebench')) {
    $rows = cargo tree --locked -p $p -e normal --prefix none |
        ForEach-Object { ($_.Split(' ')[0..1]) -join ' ' } |
        Sort-Object -Unique | Where-Object { -not $_.StartsWith("$p ") }
    "${p}: $(@($rows).Count)"
}
cargo metadata --locked --format-version 1 | ConvertFrom-Json | Select-Object -ExpandProperty packages | Select-Object name,version,license
```

Для подсчёта удалить маркер `(*)`, дедуплицировать пары имя/версия и исключить сам пакет. Результат включает normal зависимости proc-macro; build и dev рёбра не считаются. `cargo metadata` может включать и неиспользуемые для текущей платформы пакеты, поэтому лицензии нужно сопоставлять с деревом сборки.
## Проверки и последующие задачи

1. **#36, приватность границ.** Given синтетические уникальные маркеры заголовка, пути, идентификатора и пикселей на всех входах и в ошибках, when выполняются переходы каждого модуля, including неизвестные поля, then ни маркеры, ни сырые данные не встречаются в журнале; неизвестная схема отвергается. Добавить property/fuzz тесты сериализации и стороннего sink.
2. **#27, экспорт.** Given те же маркеры и разрешённые события, when пользователь просматривает и экспортирует отчёт, then экспорт побайтно совпадает с предпросмотром, содержит только схему allowlist и не содержит маркеров; отмена не создаёт файл.
3. **#38 и #120, аварийный выход.** Given синтетический panic payload с маркерами и недоступное хранилище, when происходит сбой или аварийный выход, then приложение не пишет payload, дамп, путь или кадры, не блокируется и продолжает безопасный выход. Проверить ротацию, пределы, неполную запись и отказ диска.

Эти тесты проверяют заданные входы и границы, а не математически доказывают отсутствие всех утечек. Нужны отдельный аудит зависимостей, проверка сторонних логгеров, fuzz и review перед выпуском. Реальные окна, журналы пользователя и профили не использовались.
