# R-04 Дизайн-референсы и ресурсы

## Discord как ориентир ([блог](https://discord.com/blog/player-release-q12025))

Плотность Spacious/Default/Compact, изменяемый список каналов, сгруппированная панель управления звонком, mic-muted красный / camera-on зелёное свечение, темы Light/Ash/Dark/Onyx. Значения в px не публикуются.

Оценки сообщества (github.com/PINPAL/CompactDiscordServers, estimates): server rail 72px, row 48px. Прочие оценки: радиус карточки 8px, текст 14–16px, hover-строки 4px.

Не копировать: название, логотип, Clyde, иллюстрации, gg sans (проприетарный), точную палитру, имена классов.

## Шрифты

- Inter (OFL-1.1, кириллица, variable wght+opsz, `@fontsource-variable/inter`) — рекомендован.
- Geist (OFL, кириллица в Sans/Mono с v1.7.1).
- Manrope (OFL, кириллица unverified).
- Segoe UI Variable (системный, кириллица, не распространяется) — опциональный первый системный fallback.

## Иконки

Lucide (ISC, lucide-react, tree-shakable) — рекомендован; Tabler (MIT); Phosphor (MIT). Штрих ~1.5px при 16–20px.

## Файлы иконок

ICO минимум 16/24/32/48/256; размеры tray 16/20/24/32/40/48/64; отдельные light/dark варианты без плашки. `tauri icon` принимает квадратный PNG/SVG с прозрачностью и генерирует icon.ico и др.

## Motion

- UI-анимации <300ms; press 100–160ms; tooltips/popovers 125–200ms; dropdowns 150–250ms; modals 200–500ms.
- ease-out для входа/выхода, ease-in-out для перемещения на экране, никогда ease-in.
- Кривые: `cubic-bezier(0.23,1,0.32,1)` и `cubic-bezier(0.77,0,0.175,1)`.
- Reduced motion: сохранять opacity, убирать transforms.
- `motion` 15.0.2 (MIT), `import "motion/react"`, `<MotionConfig reducedMotion="user">`, `useReducedMotion()`.
