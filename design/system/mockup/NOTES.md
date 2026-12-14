# Together — mockup D-04 notes

Files: `home-light|dark.html` (1100x720), `card-light|dark.html` (520x320), `tokens.css` (SPEC §1/§3/§4/§9 1:1), `mockup.css`, `fonts/` (Tiny5 Regular/Bold, Inter Regular/Medium/SemiBold/Bold, OFL texts), `icons/LICENSE-lucide.txt`, `shots/`. Art is loaded from `../assets/` as-is. Pending copy is marked `<!-- copy:pending -->`.

## не воспроизводится 1:1 нативно
- Text rasterisation: Edge ClearType/greyscale AA vs toolkit AA; Lucide strokes are anti-aliased vectors (18 px @1.5 stroke is fractional) — native: PNG 1x/2x.
- Rounded corners (r8 / r4, light panels, source row, tiles, floating card frame) are CSS `border-radius` with AA edges; native rounded rect.
- Grid: CSS `linear-gradient` hard 1 px lines (not a cached texture). Grain: tiled PNG on the whole window (fine natively).
- 9-slice via CSS `border-image` + `image-rendering: pixelated`; native uses 9-slice with nearest sampling.
- Hover/focus/pressed via CSS `:hover/:active/:focus-visible`; card pages force hover with class `is-hover` (headless can't hover). Control-bar fade, knob tween: CSS transitions.
- Insets drawn with `box-shadow: inset 0 0 0 1px` (hover strokes, dark outlines) = plain 1 px rect natively.
- Dark primary pressed: "inner line hidden" is a 1 px solid rect over the asset's inner line (no separate asset).
- Window rounding, DWM shadow, Snap Layouts, tooltip timing (`title` attr), movie gradient banding: not shown.

## Spec ambiguities resolved (reviewer: confirm or override)
- Nav icons (spec names none): Lucide house / app-window / layers / palette / layout-grid / settings.
- Demo states: toggle «Поверх всех окон» on, «Сквозные клики» off; «Рядом» and «Баланс» selected; card bar: pin active; overlay status off. On-state strings are only noted in a comment, not rendered.
- «[Сменить]» rendered as «Сменить» (brackets = button notation); «Раскладка:» / «Режим:» keep the colon from §7; label colour text.muted, panel titles text.primary (both themes), source row lines: body.strong text.primary + caption text.muted.
- Dark sidebar/title-bar dividers use border.subtle (= surface.tile); dark/light panels have no border (spec gives none).
- Light page title face text.primary; dark face accent.strong + extrude copy +2 px.
- Grid origin = content top-left (220,32). Status text x 48 for both hearts (heart 19 px wide in dark).
- Glint (5x5) centred on the outer bottom corner points of button / card. Floating-card chip at 8 px inside the video area.
- Segmented: segments span the full 3x124 / 3x85 box, so the light selected segment's stepped corner sits over the container's 6 px chamfer at the end (visible at 2x, slight jag). Left as spec'd.
- Light selected nav item / segment use 9-slice assets; item padding reduced by the 5 px slice so text stays at x 12.
- Audit (web-design-guidelines): added `lang`, `translate="no"` on wordmark, aria labels/roles, `:focus-visible` 2 px ring (offset 0), `color-scheme`, reduced-motion for the knob tween. No skip link (static single-screen mock).
