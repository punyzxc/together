# Together — design system D-03 (screen «Главная» + floating card)
Light = ref 1 (pixel pink landing). Dark = ref 2 (maroon + pink outline). Motifs from 7 (moon) only as assets. 3–6, 8 unused.
Colors sampled with sharp (`scratchpad/design-d03/sample.js`): region `x,y w×h`, statistic. **derived** = not in a ref, computed from sampled tones.
Scale ref→UI ≈ 1.5 (ref 1 button 22 px tall → 32–44 px controls). Ref 1 grid pitch 10.3 px (profile of rows 40–60) → **16 px**.

## 1. Tokens
| Token | Light | Source (light) | Dark | Source (dark) |
|---|---|---|---|---|
| bg.app | `#F4F4F4` | ref1 30,60 20×20 median | `#2B161B` + grain PNG | ref2 0,40 736×160 lum<70 median; grain `#251014`–`#321D22` (300,60 120×60 dark/light 5 %) |
| grid.line (16 px) | `#F1F1F1` | ref1 40,40 120×60 darkest 8 % (Δ 1.03:1, faint on purpose) | `#45222F` | **derived** 22 % of ref2 wireframe `#A04E76` (0,560 200×130 r−g>70 median) |
| surface.panel | `#FDE3F0` | ref1 feature card 190,440 50×20 median | `#3E1F29` | ref2 title halo 200,192 340×11 median (the "glow" tone) |
| surface.field / tile | `#FBF8F9` | ref1 search fill 330,312 100×18 median | `#532A38` | ref2 300,230 40×15 median |
| surface.hover | `#F9ECF2` | **derived** 50 % bg→panel | `#351B22` | **derived** 50 % bg→panel |
| border.subtle | `#D3D0D2` | **derived** 25 % bg→text.muted | `#532A38` | = surface.tile |
| accent | `#F23E94` | ref1 «Get started» fill 627,15 8×14 median | `#A15779` | ref2 button fill 248,398 98×24 lum 60–140 median |
| accent.edge / side | `#D54284` | ref1 button edge 626,16 1×12 median | `#C57F9D` | ref2 button side 244,400 2×20 median |
| accent.outline | `#CB3B85` | ref1 search outline 230,308 250×3 top-8 % sat | `#E29ABD` | ref2 button bottom edge 250,426 90×1 median |
| accent.strong | `#D01764` | ref1 heart shade 150,150 19×17 darkest 8 % | `#F6AAD3` | ref2 title face 160,205 415×65 lum>150 median |
| accent.top / inner | — | — | `#FFEFFE` / `#CC7EA5` | ref2 button top 250,395 90×1; inner line 250,423 90×2 |
| extrude | — | — | `#A04C74` | ref2 title extrusion, lum 70–130 r−g>50 median |
| text.primary | `#0A0409` | ref1 card title 128,405 80×12 darkest 8 % | `#FFE3F9` | ref2 button label 255,400 85×20 lum>220 median |
| text.body | `#2B2B2B` | ref1 subtitle 250,142 240×20 darkest 1 % | `#FED2E7` | ref2 «UNLIMITED» 105,16 62×12 light 3 % |
| text.muted | `#6F636C` | **derived** ref1 card body `#7F737C` (128,422 100×20 darkest 1 %) +14 % to text.primary | `#B79DAE` | **derived** 34 % text.primary→bg |
| text.onAccent | `#FFFFFF` | **derived** (ref1 label core; 640,16 50×12 light 1 % = `#FFCCFB`, anti-aliased) | `#FFEEFF` | ref2 label 255,400 80×20 light 3 % |
| text.disabled | `#9E969C` | **derived** 35 % muted→bg | `#806874` | **derived** 60 % text→bg |
| heart | `#F81D7B` `#D01764` `#FFD1FF` | ref1 heart 150,150 19×17 sat / dark / 153,151 4×4 light | `#FFD3EE` | ref2 HUD heart 17,15 24×18 light 5 % |
| sparkle | `#CC3577` / `#FFEBFE` | ref1 605,145 25×29 dark 8 % / 615,156 6×4 light 20 % | glint `#FFEFFE` | = accent.top |
| focus ring 2 px | `#D01764` | accent.strong (4.79:1 on bg) | `#F6AAD3` | accent.strong (9.41:1) |
`palette.png` = all swatches with hex and source. Window close-hover `#C42B1C` = Windows 11 system value (OS convention, not a ref).

## 2. Contrast (WCAG 2.x, `contrast.js`) and fixes
| Pair | Ratio | Verdict / fix |
|---|---|---|
| white on accent `#F23E94` | 3.56 | fails small text → primary label **Inter Bold 19 px** (large text ≥18.66 px bold). Pink fill kept. |
| `#F23E94` text on bg / white | 3.24 / 3.56 | never used for text; pink text = accent.strong `#D01764` (4.79 on bg, 5.27 white, 4.99 field) |
| `#D01764` on surface.panel | 4.37 | no small pink text on panels; panels use text.primary/body/muted |
| ref1 grey `#7F737C` on bg / panel | 4.11 / 3.75 | darkened to text.muted `#6F636C` (5.19 / 4.74) |
| white on accent.strong (segment on) | 5.27 | pass — small selected labels sit on `#D01764`, not `#F23E94` |
| toggle-on track vs panel | 2.96 | track gets 1 px `#D01764` edge (4.37 ≥ 3:1 UI) |
| dark: `#FFE3F9` on `#A15779` | 4.24 | labels on fill use sampled `#FFEEFF` (4.56, AA); hover keeps the fill (lighter `#AE6488` would drop to 3.80) |
| dark: `#A15779` vs panel `#3E1F29` | 2.90 | filled dark controls on panels carry a ref2 edge: `#E29ABD` (6.69) or `#C57F9D` sides (4.81); on bg.app the fill alone is 3.37 |
| text.primary on bg / panel | 18.46 / 16.85 · dark 14.28 / 12.29 | pass |

## 3. Type (all TTF static files)
| Role | Font | Size/line | Use |
|---|---|---|---|
| display.title | Tiny5 Regular | 24/32 | page title «Главная»; dark: +2 px down hard copy in `extrude` (ref2 title extrusion) |
| display.section | Tiny5 Regular | 16/24 | wordmark «Together» (L text.primary, D accent.strong), panel titles (ref1 card titles are pixel) |
| display.initial | Tiny5 Bold / Regular | 32/32 card · 24/24 preview | «А», «Я» |
| button.primary | Inter Bold 19/24 (light) · Tiny5 Regular 16/16 UPPERCASE (dark, ref2 «GO HOME») | | primary only |
| body / body.strong | Inter Regular / SemiBold | 14/20 | rows, nav (ref1 nav + sub-copy are sans) |
| ui | Inter Medium | 13/16 | controls, segments, labels |
| caption / kbd | Inter Regular 12/16 · Inter SemiBold 11/16 | | secondary lines, keycaps |
Tiny5 = 8 pixel-units/em → only 16/24/32 px. Regular stem = 1 unit (2/3/4 px, exact). Bold stem = 1.25 units → half-pixel at 16/24, exact only at 32 → Bold is used at 32 px only (see `font-compare.png`). Files: Tiny5 `fonts/ttf/Tiny5-Regular.ttf` + `Tiny5-Bold.ttf` from github.com/Gissio/font_tiny5 (OFL 1.1; Google Fonts lists this repo as upstream). Inter v4.1 `Inter-4.1.zip → extras/ttf/Inter-{Regular,Medium,SemiBold,Bold}.ttf` from github.com/rsms/inter releases (OFL 1.1).
Why not Pixelify Sans (closest Latin): its TTF has **no U+041E «О», U+041F «П»** (fontkit cmap check) → «Оверлей», «Поверх» fall back. See `font-compare.png`.

## 4. Geometry
| Token | Light (ref1) | Dark (ref2) |
|---|---|---|
| spacing | 4 · 8 · 12 · 16 · 24 · 32 | same |
| radius.panel | 8 (ref1 card corner ≈5 px ×1.5) | 0 (ref2 buttons square) |
| radius.small | 4 (ref1 search inner button ≈3 px) | 0 |
| corner.step (buttons, selected) | 2 steps × 2 px (ref1 «Get started» corner) | — |
| corner.chamfer (fields) | 45°, 6 px, 1 px stairs (ref1 search bar ends) | — |
| border | 1 px | 2 px sides/bottom + 1 px top highlight (ref2 button) |
| shadow | none (ref1 is flat) | none; only text extrusion 0/+2 px `extrude` |
| decoration pixel unit | 2 px | LED cell 3 px + 1 px gap |

## 5. Components (L = light, D = dark)
| Component | Anatomy | Default | Hover | Selected / on / pressed |
|---|---|---|---|---|
| Title bar 32 px | logo 25×16 @12,8 · wordmark @44 · drag area · 3 window buttons 46×32 (Lucide minus/square/x 16) | L bg.app, 1 px border.subtle bottom · D bg.app, 1 px surface.tile | button fill surface.hover; close `#C42B1C` + white glyph | pressed: fill panel |
| Sidebar item 204×36 | pad 0 12, Lucide 18 (1.5 stroke) + gap 10 + Inter 14 | L text.body, icon text.muted · D text.body, icon text.muted | surface.hover | L `nine-selected-light` (#FDE3F0 + 1 px accent.outline 3.87, stepped), text.primary SemiBold, icon accent.strong · D fill panel + 1 px accent.side (4.81), icon accent.strong |
| Primary button h44 | label centred, pad 0 24; hover/pressed assets `nine-primary-*-hover`, `nine-primary-light-pressed` | L `nine-primary-light`, white Inter Bold 19 · D `nine-primary-dark`, «ВКЛЮЧИТЬ ОВЕРЛЕЙ» `#FFEEFF`, glints at bottom corners | L fill `#E33D8C` (derived, 3.95) · D sides → `#E29ABD` | pressed: L fill accent.edge, label +1 px down · D inner line hidden, label +1 px · disabled: L panel fill + text.disabled |
| Secondary button h32 | Inter 13 SemiBold, pad 0 12 | L `nine-field-light`, label accent.strong · D 1 px accent.outline, no fill, label text.primary | L border accent.strong · D fill surface.tile | pressed: label +1 px |
| Toggle 36×20 | track asset + square knob 12×12, 4 px inset | L `toggle-track-light-off`, knob text.muted · D `…-dark-off`, knob text.muted | knob → text.primary | on: L `…-light-on`, knob white at x 20 · D `…-dark-on`, knob `#FFEEFF` |
| Segmented h32 | container + equal segments, Inter 13 | L `nine-field-light`, labels text.body · D bg.app + 1 px accent.side | segment fill surface.hover | L `nine-segment-on-light` (#D01764) + white SemiBold · D fill accent, 1 px accent.outline, `#FFEEFF` |
| Source row 832×72 | preview tile 96×54 r4 (Lucide app-window 20, muted) · 2 lines · secondary «Сменить» | panel fill (L r8 / D square + 1 px surface.tile) | — | — |
| Card preview 240×136 | tile, initial centred, name chip bottom-left 8 px (Inter 12 SemiBold, pad 2×6) | L field fill r4, initial accent.strong, chip panel + text.primary · D tile fill, initial accent.strong, chip bg.app + text.primary | 1 px accent.outline (L) / outline (D) | — |
| Status 204×36 | heart + Inter 13 Medium | off: L `heart-r1-off`, «Оверлей выключен» text.muted · D `heart-led-r2-off`, text.muted | — | on: L `heart-r1` / D `heart-led-r2`, «Оверлей включён» text.body |
| Keycap | Inter 11 SemiBold, h20, pad 0 6, text.body | L field fill + 1 px border.subtle r4 · D tile fill | — | — |
| Floating card 320×180 | frame + video area + chip «Аня» | L frame panel r8, pad 4 → area 312×172 r4 field fill, «А» Tiny5 Bold 32 accent.strong · D `nine-frame-dark` (top 1, sides 2, bottom 2 + inner line at y 176), tile fill 2,1 316×176 (runs under the inner line at y 176; nothing transparent), «А» accent.strong, glints bottom corners | L frame + 1 px accent.outline · D outline unchanged, control bar shows | — |
| Control bar 106×28 | 4 icon buttons 24×24, gap 2, pad 2; 4 px above card, right-aligned; Lucide grip-horizontal, pin, mouse-pointer-click, eye-off (16) | L `nine-field-light`, icons text.body · D bg.app + 1 px accent.outline, icons text.primary | cell fill surface.hover / panel | active (pin/click-through on): L cell `nine-segment-on-light` white icon · D cell accent fill + 1 px accent.outline, icon `#FFEEFF` |
Icons: Lucide (ISC). Ref 1's pixel icons (bulb, calendar, stack) are 2-tone illustrations with no matching concept; drawing new ones = invention.
Every icon-only button has a tooltip = its Russian name (§7). Focus: 2 px focus ring outside the shape, no offset tricks.

## 6. Home layout (window 1100×720, px, x,y,w,h)
| Element | Box | Notes |
|---|---|---|
| Title bar | 0,0,1100,32 | window buttons at x 962/1008/1054 |
| Sidebar | 0,32,220,688 | L bg.app no grid; 1 px border.subtle at x 219 |
| Nav items | 8, 44+40·i, 204,36 (i=0…5) | Главная selected |
| Status | 8,672,204,36 | divider 1 px at y 664, x 8–212; heart at 20,683 |
| Content | 220,32,880,688 | bg.app + 16 px grid (+ grain in D); padding 20 top, 24 sides/bottom |
| Page title | 244,52,832,32 | L sparkle-r1 18×22 at 1050,57 |
| Source row | 244,100,832,72 | tile 256,109; text x 364 (y 116 / 138); «Сменить» 968,120,96,32 |
| Panel «Карточки» | 244,188,528,252 | title 260,204; tiles 260,240 and 516,240 (240×136); «Раскладка» label 260,400; segmented 384,392,372,32 (3×124) |
| Panel «Быстрые настройки» | 788,188,288,196 | title 804,204; rows 804,236 and 804,272 (256×36, toggle at x 1024); «Режим» 804,316; segmented 804,336,255,32 (3×85) |
| Primary button | 788,396,288,44 | bottoms of both columns align at y 440 |
| Hotkey hint | 244,672,832,24 | keycaps + caption, text.muted |
Floating card demo: 520×320 dark gradient `#1E1E1E→#0A0A0A` (neutral stand-in, not a theme token); card at 100,100; bar at 314,68.

## 7. Copy (ru, exact)
| Place | Text |
|---|---|
| Title bar | Together (never translated) · tooltips: Свернуть / Развернуть / Закрыть |
| Nav | Главная · Источники · Оверлей · Оформление · Раскладки · Настройки |
| Status | Оверлей выключен / *Оверлей включён* |
| Title | Главная |
| Source row | Discord — голосовой канал «Кино-вечер» · *Выбраны 2 области камеры* · *[Сменить]* |
| Panel 1 | *Карточки* · tiles «А» Аня, «Я» Я · *Раскладка:* Рядом / *Столбиком* / *Вручную* |
| Panel 2 | *Быстрые настройки* · Поверх всех окон · Сквозные клики · Режим: Эко / Баланс / Качество |
| Primary | Включить оверлей → when on: *Выключить оверлей* (D: uppercase) |
| Hint | Ctrl+Shift+O — показать или скрыть оверлей (NBSP before «—»; keys as keycaps) |
| Card bar tooltips | Перетащить · Закрепить · Сквозные клики · Скрыть |
*Italic* = proposed by design (not in the brief), needs approval. Rules: sentence case (no Title Case in Russian), «ёлочки» outside, „лапки“ inside, «…» for loading, ё where pronounced, long names truncate with «…» (one line).

## 8. Decorations (only these)
| Item | Asset | Where | Source |
|---|---|---|---|
| Faint grid 16 px | drawn lines | L content bg | ref1 page bg |
| Flat grid | drawn lines `#45222F` | D content bg | ref2 wireframe colour, terrain dropped |
| Grain | `grain-dark-64.png` tile | D whole window | ref2 bg noise range |
| Sparkle 9×11 | `sparkle-r1.svg` | L right of title (1 only) | ref1 605,145 |
| Corner glint 5×5 | `glint-r2.svg` | D primary button + floating card bottom corners | ref2 button corners |
| Pixel heart 7×7 | `heart-r1.svg`, `heart-r1-off.svg` | L status | ref1 149,149 |
| LED heart 5×4 | `heart-led-r2.svg`, `heart-led-r2-off.svg` | D status | ref2 HUD 17,15 |
| Title extrusion | text drawn twice | D page title | ref2 «WELCOME» |
| Logo | `logo-mark-light/dark.svg` | title bar | brand mark recoloured `#F23E94` / `#F6AAD3` |
Assets only (not placed this round): `cloud-r1.svg` (ref1 612,84), `moon-r7.svg` (ref7 210,67).
**Not used:** ghost mascot, «Pixo», «HEART SMASHER», anime/sakura (8), 3D «WELCOME» lettering, wireframe terrain, ref2 smooth reflected stars, pixel trees/landscape and hot-pink band (ref1 scenes), ref1 pixel feature icons, battery HUD, ref2 bloom glow (no blur; its halo tone became surface.panel), refs 3–6.

## 9. Motion
| Token | Value | Use |
|---|---|---|
| dur.fast | 120 ms | hover colour, control bar fade-out |
| dur.base | 160 ms | toggle knob slide (x 4→20), segment colour, control bar fade-in |
| dur.slow | 200 ms | floating card show/hide (opacity) |
| ease.out | cubic-bezier(0.23, 1, 0.32, 1) | every tween; no springs, no scale, no blur |
| press | label +1 px y, instant; back in 120 ms | buttons |
| hotkey | Ctrl+Shift+O shows/hides with **no** animation | frequent keyboard action |
| reduced motion | Windows «Show animations» off (SPI_GETCLIENTAREAANIMATION): position tweens = 0 ms, opacity/colour stay 120 ms | all |

## 10. Native Rust UI build notes (Slint / egui / iced)
| Component | Built from |
|---|---|
| Window, title bar, sidebar | solid fills + 1 px rects; custom caption via `WM_NCHITTEST` drag region; text Inter/Tiny5 TTF; Lucide SVG → PNG 1×/2× |
| Grid / grain | grid: 1 px lines every 16 px, drawn once into a cached texture · grain: tiled PNG |
| Primary/secondary/segmented/field/control bar | 9-slice from `assets/nine-*.svg`, insets: 6 (24 px assets) or 5 (16 px); rasterise to PNG at 1×/2×/3×, **nearest** sampling |
| Toggle | track SVG/PNG + knob rect, knob x tween |
| Panels, tiles, floating card L | rounded rect fill (r 8 / r 4), 1 px stroke on hover |
| Floating card D | `nine-frame-dark` 9-slice + tile fill + `glint-r2` PNG at corners |
| Hearts, sparkle, logo | SVG → PNG per scale; integer scale only |
| Title extrusion | draw text twice (offset 0,+2) |

**Mockup-only (HTML preview cannot match native exactly; builder marks these with a «≈» badge):** text rasterisation (ClearType in Edge vs toolkit greyscale AA; Tiny5 sharp only at 16/24/32 px and 100/200 % DPI); 125/150 % DPI makes 2 px pixel art non-integer → native must pick nearest integer scale; Win 11 window rounding, DWM shadow and Snap Layouts on the custom caption; gradient banding of the movie stand-in; tooltip timing.
