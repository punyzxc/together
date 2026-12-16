# Together - brand assets

**Concept.** A compact video camera whose body holds a heart (negative space): "Just the two of us." Rounded, soft geometry, one calm pink accent, flat colors only.

## Construction
- Master mark: 512 unit space. Body rounded rect 40..340 x 120..392 (r64), lens = rounded trapezoid 368..474, 28 unit gap (body ends at 340, lens starts at 368), heart (r~41 lobes) centered in body, cut out with `evenodd`.
- App tile (`logo-color.svg`): 1024 canvas, corner radius 230, mark scaled 1.62 and centered (~69% of tile width).
- `logo-small.svg`: 16 px grid, all edges on whole pixels, heart is a 5x4 pixel heart.
- Tray: 32 grid (2 units = 1 px at 16 px). Every coordinate is even and every edge is axis-aligned, so it is pixel-exact at 16 px (and 24/32 within 1 px of AA only on the 24 px size). Body 4..22 x 8..24 with 1 px notched corners (no curves), 5x4 px heart cut-out (8..18 x 12..20), 1 px gap, lens is a 3-step staircase 24..30 (heights 4/8/12 units -> 2/4/6 px) instead of a slanted trapezoid. `shape-rendering="crispEdges"` is set.
- `logo-mark.svg` / `logo-mono.svg` use viewBox `32 108 456 296`: the tight bounding box of the mark (x 40..474, y 120..392) plus 8 unit padding, so the files have no empty margin; the 1/8 clear space must be added by the layout.
- Colors (D-10): pink `#E58BAF` (= Theme.brand), graphite `#1C1D21` (= Theme.brand-ink; glyph on the pink tile, 6.9:1 — white on pink is only 2.4:1), tray glyphs unchanged: white / `#1E1F22`. No gradients, glow, text or filters.

## Usage rules
- Keep clear space around the mark of at least 1/8 of its height. Do not recolor, rotate, add shadows or outline.
- Use `logo-mark.svg` on white/dark surfaces; `logo-mono.svg` (currentColor) for one-color contexts.
- Below 32 px use `logo-small.svg` or tray files, never a downscaled master.

## File -> build asset
| File | Feeds |
|---|---|
| `logo-color.svg` | app icon source (1024 PNG -> ICO large sizes) |
| `logo-small.svg` | 16/20/24 px ICO entries (rasterize at exact size) |
| `installer.svg` | installer icon (NSIS/WiX). Intentionally byte-identical to `logo-color.svg`; kept as a separate file so installer art can diverge later |
| `tray-light.svg` | tray icon for LIGHT taskbar (dark glyph #1E1F22) |
| `tray-dark.svg` | tray icon for DARK taskbar (white glyph) |
| `logo-mark.svg`, `logo-mono.svg` | UI, docs, website |

`preview/` holds PNG renders (16-256 px) and `sheet.png` (tray contact sheet on light/dark, 8x magnification of 16/24 px). Previews are not build inputs. `logo-color-*` and `logo-small-*` were re-rendered after the D-10 recolor with `cargo run --release --bin brand` in `design/v2/preview` (resvg); tray files and `sheet.png` did not change.
