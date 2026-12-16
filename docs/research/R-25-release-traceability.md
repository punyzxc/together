# R-25. Прослеживаемость готовности к выпуску

Снимок на 15 декабря 2026: [PRODUCT](../../PRODUCT.md), [TASKS](../../TASKS.md), [ROADMAP](../../ROADMAP.md), [ограничения](../../KNOWN_ISSUES.md). Это инвентаризация доказательств, а не одобрение выпуска. В проверенной базе нет корневого Cargo workspace; открытые PR не считаются влитыми или прошедшими релизную проверку. Статусы: **нет** — доказательства итоговой сборки не найдены; **спайк** — есть ограниченный эксперимент, не доказательство продукта; **владелец** — итог зависит от его сценария. Для планирования: открытый PR или исследование означает «спроектировано или предложено», а не готово; отсутствие найденной реализации или отчёта означает «не подтверждено, начало работ не установлено», а не доказанное отсутствие работы. Реальный звонок и оценка комфорта заблокированы до сеанса владельца. Эти статусы не взаимозаменяемы. Ссылки на issue указывают ответственных за реализацию или проверку, не доказывают успех. Все строки с пробелами относятся к задачам A–D ниже.

## Критерии первой полезной версии

| № | Критерий PRODUCT | Задача | Доказательство и статус |
|---|---|---|---|
| 1 | Запуск Together.exe | [#11](https://github.com/punyzxc/together/issues/11), [#30](https://github.com/punyzxc/together/issues/30) | Нет релизного EXE и отчёта запуска. A |
| 2 | Найти или выбрать окно Discord | [#18](https://github.com/punyzxc/together/issues/18), [#51](https://github.com/punyzxc/together/issues/51) | Нет результата релизной сборки; владелец. A, D |
| 3 | Две живые видеокарточки | [#5](https://github.com/punyzxc/together/issues/5), [#51](https://github.com/punyzxc/together/issues/51) | [S-01](../../spikes/s01-capture/RESULTS.md): спайк, вторая карточка в одном тесте чёрная; визуальное обновление не доказано. A, D |
| 4 | Свободное размещение поверх фильма, drag/resize | [#10](https://github.com/punyzxc/together/issues/10), [#51](https://github.com/punyzxc/together/issues/51) | Нет релизного доказательства; владелец. A, D |
| 5 | Базовые рамки и формы | [#10](https://github.com/punyzxc/together/issues/10) | Нет релизного доказательства. A |
| 6 | Click-through и возврат горячей клавишей | [#10](https://github.com/punyzxc/together/issues/10), [#12](https://github.com/punyzxc/together/issues/12), [#120](https://github.com/punyzxc/together/issues/120) | [S-01](../../spikes/s01-capture/RESULTS.md) ограничен layered-режимом; надёжный выход не доказан. A, D |
| 7 | Сохранение настроек и трей | [#6](https://github.com/punyzxc/together/issues/6), [#12](https://github.com/punyzxc/together/issues/12) | Нет интеграционного результата релиза. A |
| 8 | Современный UI согласно DESIGN_SYSTEM | [#9](https://github.com/punyzxc/together/issues/9), [#11](https://github.com/punyzxc/together/issues/11) | [S-02](../../spikes/s02-ui/RESULTS.md): спайк, ввод не проверен; [#145](https://github.com/punyzxc/together/pull/145) — текущий референс кино и игры, открытый PR, не доказательство реализации. Нет оценки финального UI. A, D |
| 9 | Измерены CPU, GPU, RAM, VRAM относительно целей | [#63](https://github.com/punyzxc/together/issues/63), [#23](https://github.com/punyzxc/together/issues/23) | Нет полного релизного набора; GPU S-01 не измерен. B, D |
| 10 | Нет доступа к микрофону/камере, аккаунта и своего сервера | [#7](https://github.com/punyzxc/together/issues/7), [#36](https://github.com/punyzxc/together/issues/36) | Нет проверки итогового артефакта. C |
| 11 | Честная обработка свёрнутых и защищённых окон | [#25](https://github.com/punyzxc/together/issues/25), [#39](https://github.com/punyzxc/together/issues/39) | [S-01](../../spikes/s01-capture/RESULTS.md) измерил сворачивание; защищённое окно и UX релиза не проверены. A, D |
| Главный | Комфортно смотреть фильм с другом без понимания устройства | [#51](https://github.com/punyzxc/together/issues/51), [#8](https://github.com/punyzxc/together/issues/8) | Нет отчёта владельца; критерий субъективен, решение принимает владелец. D |

## Инженерные цели и проверки

Значения — цели, а не измеренные гарантии. Для каждой строки доказательство на точном релизном EXE: **нет**; [S-01](../../spikes/s01-capture/RESULTS.md) и [S-02](../../spikes/s02-ui/RESULTS.md) — лишь предварительные спайки. Методика [R-23](R-23-perf-gate.md) — проектирование, а не результат.

| Цель или проверка | Issue | Пробел |
|---|---|---|
| Окно за ≤1 с | [#30](https://github.com/punyzxc/together/issues/30), [#63](https://github.com/punyzxc/together/issues/63) | Нет измерения. B |
| Idle CPU около 0% | [#63](https://github.com/punyzxc/together/issues/63) | Нет измерения. B |
| Idle RAM ≤40 МБ | [#63](https://github.com/punyzxc/together/issues/63) | Нет измерения. B |
| Две карточки: CPU ≤1% | [#118](https://github.com/punyzxc/together/issues/118) | Нет измерения. B |
| Две карточки: RAM ≤100 МБ | [#63](https://github.com/punyzxc/together/issues/63) | Нет измерения. B |
| GPU отдельно | [#63](https://github.com/punyzxc/together/issues/63) | Нет измерения; численный бюджет не задан. B |
| VRAM отдельно | [#63](https://github.com/punyzxc/together/issues/63) | Нет измерения; численный бюджет не задан. B |
| EXE ≤20 МБ | [#30](https://github.com/punyzxc/together/issues/30) | Нет артефакта для измерения. B |
| Eco 15 FPS ±10% | [#23](https://github.com/punyzxc/together/issues/23) | Нет измерения. B |
| Balanced по умолчанию 30 FPS ±10% | [#23](https://github.com/punyzxc/together/issues/23) | Нет измерения. B |
| Quality до 60 FPS, стенд ±10% | [#23](https://github.com/punyzxc/together/issues/23) | Нет измерения на достаточно быстром источнике. B |
| Все карточки и превью скрыты: 0 показов, CPU как в простое | [#23](https://github.com/punyzxc/together/issues/23) | Нет измерения остановки захвата и рендера. B |
| Один час: нет падения и устойчивого роста памяти или дескрипторов; лог каждые 10 с также включает VRAM и потоки | [#24](https://github.com/punyzxc/together/issues/24) | Нет отчёта релизной сборки. B |
| Сон, устройство, монитор, DPI; встроенная и дискретная графика | [#55](https://github.com/punyzxc/together/issues/55) | Нет релизного отчёта и сравнения с Alpha. B |
| fmt, clippy, test, полный checker и доказательства | [#57](https://github.com/punyzxc/together/issues/57), [#67](https://github.com/punyzxc/together/issues/67) | Нет полного прогона workspace для релизного SHA. A |

## Правила разработки и приватности

Для всех строк доказательство на релизном SHA: **нет**; проектные заметки и открытые PR не являются доказательством. Проверку вести по C, если не указано иное.

| Правило AGENTS | Issue и пробел |
|---|---|
| Кадры на GPU, без IPC/JSON/Base64 и readback в горячем пути; исключение превью обосновано | [#5](https://github.com/punyzxc/together/issues/5), [#85](https://github.com/punyzxc/together/issues/85): нет проверки потока данных. |
| Одна сессия на источник, общая для карточек | [#5](https://github.com/punyzxc/together/issues/5): нет интеграционного доказательства. A |
| Скрытые карточки и превью останавливают capture/render; события вместо polling | [#23](https://github.com/punyzxc/together/issues/23): нет проверки. B |
| Минимум обоснованных зависимостей, лицензии и AboutSlint | [#37](https://github.com/punyzxc/together/issues/37), [#11](https://github.com/punyzxc/together/issues/11): нет релизного аудита. |
| Явный выбор и действие до захвата | [#11](https://github.com/punyzxc/together/issues/11), [#36](https://github.com/punyzxc/together/issues/36): нет интеграционной проверки. |
| Кадры не на диск и не в сеть | [#36](https://github.com/punyzxc/together/issues/36): нет отчёта. |
| Нет инъекций, токенов и приватных API Discord, обхода DRM | [#7](https://github.com/punyzxc/together/issues/7), [#36](https://github.com/punyzxc/together/issues/36): нет аудита релизного кода. |
| Нет микрофона, камеры и телеметрии; нет аккаунта и своего сервера | [#36](https://github.com/punyzxc/together/issues/36): нет аудита релиза. |
| Только off-screen non-activating GUI-тесты без разрешения; не красть фокус | [#67](https://github.com/punyzxc/together/issues/67), [#10](https://github.com/punyzxc/together/issues/10): нет доказательства поведения релиза. A |
| Нет персональных данных, заголовков окон и абсолютных пользовательских путей в коде/доках/логах | [#36](https://github.com/punyzxc/together/issues/36), [#143](https://github.com/punyzxc/together/issues/143): нет релизного аудита. |
| Click-through с рабочим выходом, окна не крадут фокус | [#120](https://github.com/punyzxc/together/issues/120): нет интеграционного доказательства. A |
| Не называть непроверенное проверенным | [#57](https://github.com/punyzxc/together/issues/57): нет релизного отчёта со статусами и SHA. A |
| Настройки и раскладки локальны | [#6](https://github.com/punyzxc/together/issues/6), [#36](https://github.com/punyzxc/together/issues/36): нет релизного аудита. |

## Предлагаемые последующие задачи и пробелы

A. Given точный релизный SHA и его EXE, When выполнены полный `crew check`, независимое ревью, синтетический off-screen E2E и проверка UI/управления, Then записаны SHA, команды, версии и результаты критериев 1–8 и 11, включая отказ hotkey и сохранение foreground. [#67](https://github.com/punyzxc/together/issues/67), [#57](https://github.com/punyzxc/together/issues/57).

B. Given точный EXE и быстрый синтетический источник, When измерены все строки бюджета, режимы, скрытие, часовой прогон и восстановление на доступном оборудовании, Then сохранены методика, значения и отклонения; пропуски открыты, решения об отклонениях принимает владелец. [#63](https://github.com/punyzxc/together/issues/63), [#24](https://github.com/punyzxc/together/issues/24), [#55](https://github.com/punyzxc/together/issues/55). Эксперименты автоматизации используют собственные off-screen окна; физические сценарии выполняет владелец отдельно.

C. Given релизные исходники, зависимости и артефакт, When выполнены аудит разрешений, потоков данных, сети, диска, логов, лицензий и защитных ограничений, Then каждому правилу сопоставлен проверяемый отчёт без персональных данных, а любые нарушения блокируют выпуск. [#36](https://github.com/punyzxc/together/issues/36), [#37](https://github.com/punyzxc/together/issues/37).

D. Given проверенный кандидат и согласованный протокол, When владелец выполнит один реальный сценарий звонка и отметит комфорт и ограничения, Then отчёт связывает результат с SHA и не содержит имён или заголовков окон. [#8](https://github.com/punyzxc/together/issues/8), [#51](https://github.com/punyzxc/together/issues/51). Комфорт нельзя вывести из автоматических тестов; решение — за владельцем.

**Инвентаризация проверок на main `bcb1ef0`.** Наличие файлов не означает, что они выполнялись в этом исследовании или проверяют релизный продукт:

| Проверка | Связь и ограничение |
|---|---|
| [appearance.test.mjs](../../tests/acceptance/appearance.test.mjs) | Проверяет документацию и валидатор контракта оформления/событий; относится к правилам будущей синхронизации из PRODUCT, не доказывает визуальные рамки критерия 5 или безопасность работающего приложения. |
| [roadmap.test.mjs](../../tests/acceptance/roadmap.test.mjs) | Проверяет структуру плана и ссылки; инфраструктура управления, не отдельный продуктовый критерий и не свидетельство готовности. |
| [layout-synth unit](../../tools/layout-synth/src/main.rs) и [integration](../../tools/layout-synth/tests/generator.rs) | Проверки синтетического генератора раскладок: инструмент для дальнейших испытаний геометрии, связь с критерием 4 косвенная; поведение карточек приложения не доказано. |
| Privacy в `crew check` | Проверка рабочего дерева правилами crew; относится к правилам отсутствия секретов и персональных данных, но не заменяет аудит потоков данных и поведения релизного приложения (C). В текущем полном прогоне прошла; Rust-шаги пропущены без корневого Cargo.toml. |

A должна повторить инвентаризацию на релизном SHA и сопоставить новые тесты с критериями или объяснить их как инфраструктурные. Открытые PR [#43](https://github.com/punyzxc/together/pull/43), [#104](https://github.com/punyzxc/together/pull/104), [#72](https://github.com/punyzxc/together/pull/72) и [#73](https://github.com/punyzxc/together/pull/73) не являются доказательством main.

## Минимальный выпускной барьер

На точном релизном коммите и неизменённых файлах: полный локальный `crew check` с fmt/clippy/test и доступным E2E; независимое ревью и guard по ROADMAP; пройти A–C, снять все обязательные измерения B и получить решение по отклонениям; на чистой Windows проверить установку, обновление, удаление и откат ([#56](https://github.com/punyzxc/together/issues/56)); зафиксировать версию, SHA и контрольные суммы EXE/установщика и проверить именно их. Владелец проходит D и явно решает вопрос выпуска ([#57](https://github.com/punyzxc/together/issues/57)). Любая пересборка требует повторной проверки артефактов. Это рекомендация; пропущенные проверки не становятся успешными.

## Короткий сеанс владельца

После подготовки кандидата и отдельного часового автоматизированного прогона:

- Записать версию/SHA и контрольные суммы проверенных файлов, конфигурацию оборудования и результат чистой установки.
- За 15 минут по [#8](https://github.com/punyzxc/together/issues/8) выбрать окно своего звонка, проверить две живые карточки поверх фильма, перемещение, размер, фокус и возврат из click-through.
- Проверить сворачивание и восстановление источника, трей и настройки после перезапуска; отметить честность сообщения о недоступном содержимом при наличии подходящего собственного тестового окна.
- Зафиксировать обезличенный результат и комфорт, сверить готовые замеры CPU/GPU/RAM/VRAM и нерешённые отклонения; принять решение о выпуске или вернуть пробелы в работу.

Этот сеанс не заменяет часовой soak, отдельные проверки двух GPU, сна/мониторов, аудит приватности и установку/откат из B–C и #56. Если оборудование недоступно, пробел остаётся открытым для решения владельца; считать его пройденным нельзя.
