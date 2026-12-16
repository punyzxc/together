# Релиз и сборка

## Supply chain

Лицензии, дубликаты версий, источники и уязвимости зависимостей проверяет
[cargo-deny](https://embarkstudios.github.io/cargo-deny/). Политика лежит в
`deny.toml` в корне репозитория (формат cargo-deny 0.18+, `version = 2`).

### Как запустить

```
cargo install cargo-deny --locked
cargo deny check licenses bans sources
cargo deny check advisories
```

`advisories` читает базу RustSec из сети; остальные проверки работают офлайн.
Пока GitHub Actions заблокированы, проверку запускают локально перед PR.

### Разрешённые лицензии и зачем

| Лицензия | Зачем |
|---|---|
| MIT, Apache-2.0 | основная масса экосистемы (windows-rs, serde) |
| BSD-2-Clause, BSD-3-Clause, ISC, Zlib | мелкие утилитные крейты |
| Unicode-3.0, Unicode-DFS-2016 | таблицы Unicode (unicode-ident) |
| OFL-1.1 | только шрифты (Inter), не код |
| LicenseRef-Slint-Royalty-free-2.0 | только для крейтов Slint (исключение в `deny.toml`) |

GPL-3.0 намеренно не разрешена. Крейты рабочего пространства (`publish = false`)
не имеют поля `license`, поэтому для них включено `private = { ignore = true }`.

### Slint

Slint распространяется как `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR
LicenseRef-Slint-Software-3.0` (проверено в метаданных крейта slint 1.19.1).
Together использует вариант **Royalty-free-2.0**, а не GPL. Обязательство этой
лицензии: показывать виджет **AboutSlint** на экране «О программе». Без него
распространять сборку нельзя.

На момент добавления проверки Slint ещё не входит в дерево зависимостей
workspace (приложение `app/` не влито); исключения в `deny.toml` начнут
действовать после его появления.

### Дубликаты версий

`multiple-versions = "warn"`. Сейчас все крейты `windows*` в одной версии
(0.62.x), дубликатов нет. Единственное предупреждение: `syn` 2.x и 3.x (только
proc-macro, на этапе сборки). Если появится второй мажор `windows*`, его
добавляют в `skip` с причиной, а не заглушают.

### Предложение: шаг в crew.config.json

`crew.config.json` защищён, эта задача его не меняет. Предлагаемый шаг для
владельца файла:

```json
{
  "name": "deny",
  "run": "cargo deny check licenses bans sources",
  "when_exists": "deny.toml"
}
```

Проверку `advisories` стоит добавить отдельным шагом после появления CI с сетью.
