# R-17: живое превью источника внутри окна Slint

Задача: GitHub issue #85. Статус: исследование и дизайн, продуктового кода нет. Нужно для выбора источника (#53), редактора регионов и Appearance Studio (#26). Кадры не идут через CPU (AGENTS.md, dev rules).

Условные обозначения: **[Ф]** проверенный факт (источник указан), **[П]** предположение, которое снимает эксперимент из раздела 5. Пути к исходникам Slint даны относительно crate в локальном реестре Cargo (версия 1.19.1, та же, что закреплена в `app/Cargo.toml` как `slint = "=1.19.1"`; `default-features = false`, `backend-winit`, `renderer-software`).

## 1. Исходные условия

- **[Ф]** Окно управления: winit + `renderer-software` (ADR-0006: exe 14.4 MB, WS 22.4 MB / Private 6.7 MB в S-02). Софт-рендерер показывает окно через `softbuffer` и `present_with_damage` (`i-slint-backend-winit/renderer/sw.rs`), то есть пиксели окна рисуются GDI-путём, а не swap chain.
- **[Ф]** Сегодня превью: единичный кадр с GPU-readback, до 960 px, по действию пользователя (`app/src/still.rs`, ветка T-14). Это допустимое исключение для стопкадра, но не для живого видео.
- **[Ф]** Кадры приходят как `ID3D11Texture2D` (`FrameSnapshot`) на общем D3D11-устройстве capture. `together-overlay` (ветка T-15) уже рисует crop+шейдер из `FrameInput { srv, content_size, generation }` в swap chain: `CreateSwapChainForComposition`, `FLIP_SEQUENTIAL`, `PREMULTIPLIED`, `DXGI_SCALING_STRETCH`, затем `CreateTargetForHwnd` + visual (`crates/together-overlay/src/gfx.rs`, `CardSurface::new(pipeline, hwnd, w, h)`), на своём потоке, с `ID3D11Multithread`.
- **[Ф]** Цели AGENTS.md: exe <=20 MB, idle RAM <=40 MB. Запас по exe около 5.6 MB, по RAM около 17 MB WS относительно замера S-02 (замер без живых карточек).

## 2. Варианты и вердикты

### A. Дочерний DComp visual / дочернее HWND над placeholder

Подварианты:

- **A1: DComp-цель на самом окне Slint (без дочернего HWND).** `IDCompositionDevice::CreateTargetForHwnd(slint_hwnd, ...)`, visual со swap chain позиционируется `SetOffsetX/Y` и `SetClip` по прямоугольнику placeholder.
- **A2: дочернее HWND** (`WS_CHILD`, создаём сами), DComp-цель на нём.

Факты:

- **[Ф]** [CreateTargetForHwnd](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-idcompositiondevice-createtargetforhwnd): окно может быть top-level или дочерним, но должно принадлежать вызывающему процессу (не потоку). Слои окна снизу вверх: (1) то, что нарисовано через GetDC / `Present`; (2) DComp-дерево; (3) дочерние окна; (4) topmost-дерево DComp. На окно максимум две цели (topmost и нет).
- **[Ф]** Следствие для Slint: пиксели софт-рендерера (слой 1) всегда под DComp-деревом. Это не зависит от рендерера: swap chain Skia/femtovg тоже слой 1 (**[П]**, детали wgpu не читал). Поэтому A1 работает с `renderer-software` без смены рендерера и без новых зависимостей Slint.
- **[Ф]** Доступ к HWND: `slint::Window::window_handle()` возвращает `WindowHandle`, реализующий `raw_window_handle_06::HasWindowHandle` (`i-slint-core/api.rs`, под feature `raw-window-handle-06`; в `app/Cargo.toml` он сейчас не включён, это стабильный API, включается одной строкой). Для winit-объекта есть `WinitWindowAccessor::with_winit_window`, но за `unstable-winit-030` (`i-slint-backend-winit/lib.rs`), он нам не нужен.
- **[Ф]** winit 0.30 по умолчанию ставит `WS_CLIPCHILDREN` (`winit/src/platform_impl/windows/mod.rs`, `clip_children: true`), так что A2 не затирается GDI-презентом родителя (**[П]** для softbuffer-пути, проверить).
- **Airspace [Ф по MS, следствие]:** Slint не может нарисовать ничего поверх visual. Затронуты: popups/меню Slint над превью (в winit-бэкенде они рисуются в том же окне, **[П]**), подсказки, фокус-кольца, ручки и направляющие региона, скругления, прокрутка.
- **[Ф]** Мышь: DComp visual не является hit-test целью, события идут в окно Slint, и `TouchArea` под превью работает как обычно (A1). У A2 дочернее HWND забирает мышь; нужен `HTTRANSPARENT` в `WM_NCHITTEST` (**[П]**: между потоками прозрачность работает не всегда) либо проброс событий вручную.
- **[П]** A2 на потоке overlay при родителе на UI-потоке присоединяет очереди ввода потоков (поведение `SetParent`/`CreateWindowEx` между потоками), риск зависаний. Поэтому A2 допустимо создавать только на UI-потоке.

Вердикт: **A1 рекомендуется как гипотеза для спайка, совместимость не подтверждена**; A2 запасной вариант, только если A1 не пройдёт эксперимент E1 (например, DComp-цель окна занята рендерером). Варианты решения airspace описаны в разделе 3, открытые вопросы — в разделе 4.

### B. Импорт GPU-текстуры в Slint

Факты по 1.19.1:

- **Software** **[Ф]**: `Renderer::set_rendering_notifier` по умолчанию возвращает `SetRenderingNotifierError::Unsupported` (`i-slint-core/renderer.rs`); у `i-slint-renderer-software` переопределения нет (поиск по `lib.rs` пуст). Единственный путь картинки: `Image::from_rgba8*` из CPU-буфера. Вердикт: **не годится**.
- **femtovg (OpenGL)** **[Ф]**: `renderer-femtovg` включает OpenGL (`slint/Cargo.toml`). Текстуры принимаются только как `BorrowedOpenGLTextureBuilder` (GL_TEXTURE_2D, RGBA, текстура того же GL-контекста; `i-slint-core/graphics/image.rs`). Наш кадр в D3D11, значит нужен WGL-интероп NV_DX_interop2 (**[П]**, расширение зависит от драйвера). Вердикт: **хрупко, не рекомендуется**.
- **femtovg-wgpu** **[Ф]**: feature `renderer-femtovg-wgpu` + `unstable-wgpu-29/30`; `Image::try_from(wgpu::Texture)`, `BackendSelector::require_wgpu_30` (`slint/lib.rs`, модуль `wgpu_30`). API помечен unstable и может меняться в минорных релизах.
- **Skia D3D** **[Ф]**: `renderer-skia` на Windows рисует через D3D12 поверх wgpu (`i-slint-renderer-skia/lib.rs`, `default_direct3d`: "Direct3D 12, through WGPU"; `skia-safe` с `d3d`), не через D3D11. README crate: Skia "at the cost of a larger binary and a heavier build".
- Для обоих wgpu-путей **[П]**: общую текстуру D3D11 нужно открыть в D3D12 по NT shared handle и обернуть через wgpu-hal (`unsafe`), плюс межAPI-синхронизация (keyed mutex или fence). Сложность и риск гонок значительно выше, чем A1.
- **Цена [Ф/П]:** размер exe Skia/wgpu **не измерен** (в S-02 есть только software: 14.4 MB; "size-optimized сборка не измерена"). Лимит 20 MB оставляет 5.6 MB; Skia-safe со статической Skia, судя по общей практике, этот запас превышает (**[П]**, не измерено). Влияние на RAM, VRAM и idle CPU не измерено.
- **Airspace:** снят (превью внутри сцены Slint, popups над ним работают, скругления через `clip`), это единственное реальное преимущество.

Вердикт: **импорт wgpu-текстуры предусмотрен API, но перенос D3D11 и бюджет exe/RAM не проверены; пока не выбирать для 1.0**, пересмотреть если airspace A1 окажется неприемлемым (E2/E3).

### C. DWM thumbnail в главном окне

- **[Ф]** [DwmRegisterThumbnail](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmregisterthumbnail): и destination, и source обязаны быть top-level окнами (иначе `E_INVALIDARG`); destination должно принадлежать нашему процессу. Дочернее HWND как destination исключено. Минимум Windows Vista.
- **[Ф]** [DWM_THUMBNAIL_PROPERTIES](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ns-dwmapi-dwm_thumbnail_properties): `rcDestination`, `rcSource` (кроп), `opacity`, `fVisible`, `fSourceClientAreaOnly`. Скруглений, шейдеров, ручек нет.
- **[П]** Thumbnail рисуется поверх содержимого destination (тот же airspace, что A1) и не использует наш захват: показывает живое окно источника, а не то, что видит Capture Engine (защищённое, заслонённое, свёрнутое окно поведут себя по-разному, "честное состояние" T-47 не соблюдается).
- **Плюс [П]:** отдельная WGC-сессия для thumbnail может не понадобиться. Стоимость DWM не измерена.
- Вердикт: **не основной путь**. Деградация возможна только после проверки соответствия источнику, приватности и airspace; для региона/шейдера всё равно нужен DComp (ручки, скругление). Связь с R-15 (сравнение механизмов захвата): thumbnail не заменяет Capture Engine, потому что кропы по участникам должны совпадать с карточками.

### Сводка

| Вариант | Renderer | Exe / RAM | Airspace | Вердикт |
|---|---|---|---|---|
| A1 DComp visual на окне Slint | проверять software | не измерено | есть, решение проверить | **кандидат для спайка** |
| A2 дочернее HWND | проверять software | не измерено | есть + ввод | запасной |
| B Slint texture import | Skia D3D12 / femtovg-wgpu (unstable) | не измерено | интеграцию проверить | отложен |
| C DWM thumbnail | проверять software | не измерено | порядок проверить | кандидат после эксперимента |

## 3. Рекомендация: A1 с переиспользованием рендерера `together-overlay`

Принцип: Slint владеет раскладкой и вводом; GPU-кадр рисует визуал `PreviewSurface` над placeholder; всё, что должно быть над видео (ручки, направляющие), рисует шейдер, а не Slint.

### Эскиз: `.slint`

```slint
// Placeholder: только геометрия и ввод; сам не рисует видео.
export component PreviewHost inherits Rectangle {
    in property <bool> active: false;           // страница видима и окно не свёрнуто
    in property <bool> frozen: false;           // popup: скрыть visual, не выполнять readback
    in property <bool> has-still: false;         // есть ранее полученный стопкадр
    in property <image> still;                  // только ранее полученный стопкадр
    out property <length> px-x: self.absolute-position.x;
    out property <length> px-y: self.absolute-position.y;
    callback geometry-changed(length, length, length, length);   // x, y, w, h в логических px
    callback pointer(PointerEvent, length, length);              // для выбора региона
    changed width => { root.geometry-changed(px-x, px-y, self.width, self.height); }
    changed height => { root.geometry-changed(px-x, px-y, self.width, self.height); }
    changed px-x => { root.geometry-changed(px-x, px-y, self.width, self.height); }
    changed px-y => { root.geometry-changed(px-x, px-y, self.width, self.height); }
    // Без ранее полученного стопкадра остаётся нейтральный фон placeholder.
    if (root.frozen || !root.active) && root.has-still: Image { source: root.still; image-fit: contain; }
    TouchArea { pointer-event(e) => { root.pointer(e, self.mouse-x, self.mouse-y); } }
}
```

`absolute-position` есть у любого элемента (**[Ф]** `i-slint-compiler/typeregister.rs`), `changed` и `Window::is_minimized/scale_factor` есть в 1.19 (`i-slint-core/api.rs`).

### Эскиз: Rust

```rust
// app/src/preview.rs (будущая задача, не часть R-17)
pub struct PreviewSurface { /* handle к потоку overlay, Arc<FrameSlot> */ }
impl PreviewSurface {
    pub fn attach(hwnd: HWND, source: &CaptureSubscription) -> Result<Self>; // CreateTargetForHwnd(hwnd)
    pub fn set_rect(&self, phys: RectPx, radius_px: f32);   // SetOffset/SetClip + ResizeBuffers
    pub fn set_overlay(&self, overlay: RegionOverlay);      // рамка/ручки, рисует шейдер
    pub fn set_active(&self, on: bool);                     // false: SetContent(None) + отписка
}
```

Подписка `CaptureSubscription` считает потребителей на сессию захвата: превью и карточки делят одну сессию.

### Поток событий

1. **Resize / layout.** `geometry-changed` (логические px) -> `rect_phys = logical * window().scale_factor()` -> `set_rect`. Swap chain имеет `DXGI_SCALING_STRETCH`, пока `ResizeBuffers` на потоке overlay не выполнен, старый буфер может растягиваться. Отсутствие разрыва и рассинхронизации не гарантировано и проверяется экспериментом. Кроп/aspect считает шейдер по `content_size` без CPU-копии.
2. **DPI.** winit `ScaleFactorChanged` приходит в Slint (`WindowEvent::ScaleFactorChanged`, `winitwindowadapter.rs`); обрабатываем событие изменения масштаба платформы и обновление геометрии через событийный мост, API которого предстоит проверить и пересчитываем физический rect, затем `ResizeBuffers`. Перенос между мониторами отдельный сценарий E3.
3. **Тема.** Тема меняет только токены Slint; видео не затрагивается. Рамка и фон под скругление берутся из токенов при `set_rect`.
4. **Popup/меню над превью.** Slint-popup выставляет `frozen = true`: `PreviewSurface.set_active(false)` и Slint рисует `still` (только ранее полученный `still.rs` по явному действию пользователя; иначе нейтральный placeholder) в placeholder; после закрытия возврат. Альтернатива: `SetClip` вырезает пересечение с popup (надо знать его rect, **[П]**).
5. **Hide.** Триггеры: страница скрыта, `is_minimized()`, окно закрыто в трей, popup. `set_active(false)` делает `visual.SetContent(None)`, отписывает превью от `CaptureSubscription`; если потребителей нет (нет карточек), сессия захвата ставится на паузу и рендер останавливается (правило "скрыто = пауза", без polling: события). Цель скрытого превью — отсутствие собственной работы захвата и рендера, что требуется измерить. Могут оставаться swap chain (около 2 буферов на размер превью, VRAM, а не CPU) и пара COM-объектов; полный `Drop` при закрытии страницы.
6. **Show.** Подписка, первый кадр после `FrameSlot::set`; до него Slint показывает `still` или состояние "ожидание кадра".
7. **Ручки региона.** События `pointer` из `TouchArea` (ввод идёт в Slint) -> Rust обновляет `RegionOverlay` -> шейдер рисует рамку/ручки/направляющие в том же swap chain. Readback нет.

Скругления: premultiplied-alpha swap chain + маска в шейдере (как `Shape::Rounded` в карточках); `IDCompositionRectangleClip` запасной вариант (**[П]**: качество кромки).

## 4. Открытые вопросы

1. **[П]** DComp-цель на HWND, созданном winit, а swap chain и device на потоке overlay: допустимо ли по потокам и не конфликтует ли с чем-то у Slint? (MS требует только тот же процесс.)
2. **[П]** `softbuffer`-презент не затирает visual и не мерцает при частичном damage.
3. **[П]** Может ли `IDCompositionDevice` overlay-потока вызываться синхронно с UI-потока (нужна синхронность `SetOffset` с resize); иначе один кадр лага.
4. **[П]** Появление popup/меню Slint в том же окне (winit-бэкенд) и их z-order относительно слоя 2.
5. **[П]** Нет ли у winit/Slint уже созданной DComp-цели на этом окне (лимит двух на окно).
6. Стоимость RAM/VRAM скрытого и видимого превью, измеренная (CPU/GPU/RAM/VRAM по AGENTS.md).
7. Бюджет exe Skia-пути (не измерен): нужен только если A1 отклонён.

## 5. Эксперименты (без видимых окон)

Все делаются на собственных тестовых окнах (не на звонках пользователя): окно создаётся вне рабочей области монитора, без активации, захват собственного окна или readback swap chain внутри теста допустим только в тесте (не в продукте).

- **E1 (A1 жизнеспособность).** Given Slint-окно (software) на координатах вне мониторов, с placeholder 320x180 и синтетической текстурой-градиентом на общем D3D11-устройстве, When присоединён `PreviewSurface` и окно захвачено WGC, Then при наличии валидных кадров пиксели внутри rect совпадают с градиентом (в допуске), снаружи цвет Slint; в логе нет ошибок `CreateTargetForHwnd`. Если off-screen окно не композитится или кадры недоступны, результат не подтверждён, а не пройден.
- **E2 (popup/airspace).** Given тот же стенд, When открыт Slint-popup поверх rect и `frozen = true`, Then в захвате в области popup пиксели Slint/стопкадра, не видео; после закрытия видео возвращается.
- **E3 (resize/DPI).** Given окно, When меняется размер в цикле и `SLINT_SCALE_FACTOR` (**[П]**, проверить в `i-slint-backend-winit`) переключается 1.0/1.5/2.0 между запусками, Then rect visual всегда равен placeholder (допуск 1 px), нет кадров с чёрным/растянутым содержимым дольше одного кадра.
- **E4 (hide/pause).** Given превью активно, When `set_active(false)` и окно свёрнуто, Then счётчик кадров capture и render замирает (0 за 5 с), CPU около 0%, RAM/VRAM фиксируются; после показа кадры возобновляются.
- **E5 (fallback B/C, только при провале E1/E2).** Минимальный прототип A2 (дочернее HWND на UI-потоке) и/или DWM thumbnail на собственном тестовом окне-источнике.

## 6. Предлагаемые задачи

1. **PreviewSurface в `together-overlay`.** Given общий `Pipeline` и HWND окна Slint, When создаётся `PreviewSurface::attach` и вызывается `set_rect`/`set_active(false)`, Then DComp-визуал показывает кадр crop+шейдер без readback, при `set_active(false)` контент снимается и подписка отдаётся. Risk: средний.
2. **Спайк E1-E4 (тесты, off-screen).** Given стенд из раздела 5, When тесты запущены, Then все четыре проходят в `cargo test` без видимых окон и результаты замеров лежат в evidence.
3. **PreviewHost в `.slint` + интеграция в источник/регион (#53).** Given `PreviewHost`, When размер/DPI/страница меняются, Then превью следует за placeholder, popup скрывает DComp visual до показа уже имеющегося стопкадра либо безопасного placeholder. Автоматический readback при открытии popup не допускается, а ручки региона рисует шейдер.
4. **Подписки capture с refcount ("скрыто = пауза").** Given превью и карточки на одном источнике, When скрыты все потребители, Then сессия захвата ставится на паузу, при показе возобновляется; тест на счётчик кадров.

## 7. Источники

- [Slint 1.19.1 features](https://docs.rs/crate/slint/1.19.1/source/Cargo.toml.orig), [Slint 1.19.1 source and WGPU API](https://docs.rs/crate/slint/1.19.1/source/lib.rs), [PR #104](https://github.com/punyzxc/together/pull/104) закрепляет 1.19.1 в Cargo.lock. Slint 1.19.1: `slint/Cargo.toml`, `slint/lib.rs`, `i-slint-core/api.rs`, `i-slint-core/renderer.rs`, `i-slint-core/graphics/image.rs`, `i-slint-backend-winit/lib.rs`, `i-slint-backend-winit/renderer/sw.rs`, `i-slint-renderer-skia/{lib.rs,README.md,Cargo.toml}`, `i-slint-compiler/typeregister.rs`; docs: [Slint Rust](https://docs.slint.dev/latest/docs/rust/slint/)
- winit 0.30.13: `src/platform/windows.rs`, `src/platform_impl/windows/mod.rs` (`clip_children`)
- Microsoft Learn: [CreateTargetForHwnd](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-idcompositiondevice-createtargetforhwnd), [DCompositionCreateDevice](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-dcompositioncreatedevice), [DwmRegisterThumbnail](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmregisterthumbnail), [DWM_THUMBNAIL_PROPERTIES](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ns-dwmapi-dwm_thumbnail_properties)
- Репозиторий: ARCHITECTURE.md ("Live-превью в главном окне"), ADR-0006, spikes/s02-ui/RESULTS.md, ветки T-14 (`app/src/still.rs`, `app/Cargo.toml`) и T-15 (`crates/together-overlay`)
