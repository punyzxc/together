# detect-eval

Автономная утилита для оценки синтетических разметок layout-synth. Путь к каталогу содержит JSON-файлы ground truth с `layout` и `tiles`. PNG не читаются. Каждому stem соответствует запись JSON прогноза, пропуски и неизвестные stem являются ошибкой.

```json
{"grid-1-1280x720-0000":[{"x":0.1,"y":0.1,"width":0.4,"height":0.4,"confidence":0.9}]}
```

```powershell
cargo run --release -- --fixtures fixtures --predictions predictions.json --format json
cargo run --release -- --fixtures fixtures --predictions predictions.json --format markdown
```

Координаты нормированы в 0..1, размеры положительные, confidence в 0..1. До четырёх истинных плиток и 32 прогнозов на кадр. Camera-off считается плиткой. Необязательное поле ground truth `ambiguous: true` отмечает спорный кадр. Он считается низкоуверенным, если прогнозы есть и все confidence ниже 0,75. Отсутствие прогнозов учитывается отдельно как abstention. Это определение кадра, не отдельной плитки.

IoU усредняется по истинным плиткам с нулём для несопоставленных на каждом пороге. Верхний IoU использует порог 0,5. Для каждого порога 0,5 и 0,75 независимое взаимно однозначное сопоставление максимизирует число совпадений, затем сумму IoU. Precision и recall агрегируются по семейству. Для непустой разметки без прогнозов оба равны нулю. При отсутствии знаменателя JSON содержит null, Markdown пишет undefined. UI-only показывает долю кадров с любым ложным прогнозом и число кадров. Метрики по ambiguous также содержат число кадров. Истинно отрицательные области внутри кадров с плитками отдельно не размечены, поэтому их ложноположительная площадь не измеряется.

Пример результата JSON

```json
{"ui_only":{"frames":2,"false_positive_frames":1,"false_positive_rate":0.5},"ambiguous":{"frames":1,"abstained_frames":1,"low_confidence_frames":0,"low_confidence_rate":0.0}}
```
