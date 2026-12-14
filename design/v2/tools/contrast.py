"""WCAG contrast of Together design tokens (D-10).
Usage: python design/v2/tools/contrast.py design/v2/ui/tokens.slint
Reads `dark ? #.. : #..` color tokens, composites translucent tokens over their base, prints tables.
"""
import sys
def lum(h):
    h=h.lstrip('#'); r,g,b=[int(h[i:i+2],16)/255 for i in (0,2,4)]
    f=lambda c: c/12.92 if c<=0.04045 else ((c+0.055)/1.055)**2.4
    return 0.2126*f(r)+0.7152*f(g)+0.0722*f(b)
def cr(a,b):
    la,lb=lum(a),lum(b); hi,lo=max(la,lb),min(la,lb); return (hi+0.05)/(lo+0.05)
import re, sys
src = open(sys.argv[1], encoding='utf-8').read()
T = {'dark': {}, 'light': {}}
for name, d, l in re.findall(r'property <color> ([\w-]+):\s+dark \? (#[0-9A-Fa-f]+) : (#[0-9A-Fa-f]+);', src):
    T['dark'][name] = d; T['light'][name] = l
def rgba(h):
    h = h.lstrip('#'); a = int(h[6:8], 16)/255 if len(h) == 8 else 1.0
    return [int(h[i:i+2], 16) for i in (0, 2, 4)], a
def over(fg, bg):  # composite fg (maybe alpha) over opaque bg -> hex
    (f, a), (b, _) = rgba(fg), rgba(bg)
    return '#' + ''.join(f'{round(f[i]*a + b[i]*(1-a)):02X}' for i in range(3))
def c(th, fg, bg, layer=None):
    t = T[th]; b = t[bg] if bg in t else bg
    if layer: b = over(t[layer], b)
    f = t[fg]
    if len(f) == 9: f = over(f, b)
    return cr(f, b)
TEXT = [  # (label, fg, bg, layer, min)
 ('Text primary / bg', 'text-primary', 'bg', None, 4.5),
 ('Text primary / sidebar', 'text-primary', 'sidebar', None, 4.5),
 ('Text primary / surface', 'text-primary', 'surface', None, 4.5),
 ('Text primary / elevated', 'text-primary', 'elevated', None, 4.5),
 ('Text primary / selected nav (sidebar)', 'text-primary', 'sidebar', 'selected-layer', 4.5),
 ('Text primary / scrim on media (tile chip)', 'text-primary', 'media', 'scrim', 4.5),
 ('Text secondary / bg', 'text-secondary', 'bg', None, 4.5),
 ('Text secondary / sidebar', 'text-secondary', 'sidebar', None, 4.5),
 ('Text secondary / surface', 'text-secondary', 'surface', None, 4.5),
 ('Text secondary / elevated', 'text-secondary', 'elevated', None, 4.5),
 ('Danger text / danger pill on sidebar', 'danger', 'sidebar', 'danger-subtle', 4.5),
 ('Text secondary / control-fill (placeholder)', 'text-secondary', 'control-fill', None, 4.5),
 ('Accent as text / bg', 'accent', 'bg', None, 4.5),
 ('Accent as text / surface', 'accent', 'surface', None, 4.5),
 ('Accent as text / elevated', 'accent', 'elevated', None, 4.5),
 ('On-accent label / accent fill', 'on-accent', 'accent', None, 4.5),
 ('On-accent label / accent-hover', 'on-accent', 'accent-hover', None, 4.5),
 ('On-accent label / accent-pressed', 'on-accent', 'accent-pressed', None, 4.5),
 ('Success text / surface', 'success', 'surface', None, 4.5),
 ('Success text / success pill on surface', 'success', 'surface', 'success-subtle', 4.5),
 ('Success text / success pill on sidebar', 'success', 'sidebar', 'success-subtle', 4.5),
 ('Warning text / warning pill on surface', 'warning', 'surface', 'warning-subtle', 4.5),
 ('Warning text / warning pill on sidebar', 'warning', 'sidebar', 'warning-subtle', 4.5),
 ('Danger text / surface', 'danger', 'surface', None, 4.5),
 ('Danger text / elevated (menu)', 'danger', 'elevated', None, 4.5),
 ('Danger text / danger pill on surface', 'danger', 'surface', 'danger-subtle', 4.5),
 ('On-danger label / danger fill', 'on-danger', 'danger', None, 4.5),
 ('On-danger label / danger-hover', 'on-danger', 'danger-hover', None, 4.5),
 ('Text secondary / surface + hover-layer', 'text-secondary', 'surface', 'hover-layer', 4.5),
 ('Text secondary / sidebar + hover-layer', 'text-secondary', 'sidebar', 'hover-layer', 4.5),
 ('Danger-hover / elevated + hover-layer (menu item)', 'danger-hover', 'elevated', 'hover-layer', 4.5),
 ('Text primary / elevated + hover-layer (menu item)', 'text-primary', 'elevated', 'hover-layer', 4.5),
]
NONTEXT = [
 ('Border-strong (inputs, off toggle) / surface', 'border-strong', 'surface', None, 3),
 ('Border-strong / bg', 'border-strong', 'bg', None, 3),
 ('Focus ring / bg', 'focus-ring', 'bg', None, 3),
 ('Focus ring / surface', 'focus-ring', 'surface', None, 3),
 ('Focus ring / sidebar', 'focus-ring', 'sidebar', None, 3),
 ('Accent fill (toggle on, slider) / surface', 'accent', 'surface', None, 3),
 ('Toggle-on knob (on-accent) / accent', 'on-accent', 'accent', None, 3),
 ('Toggle-off knob (text-secondary) / surface', 'text-secondary', 'surface', None, 3),
 ('Border (decorative divider) / surface', 'border', 'surface', None, 0),
]
fails = 0
for title, rows in (('Text (AA 4.5:1)', TEXT), ('Non-text (1.4.11, 3:1)', NONTEXT)):
    print(f'\n{title}\n| Pair | Dark | Light |\n|---|---|---|')
    for lab, fg, bg, layer, mn in rows:
        d, l = c('dark', fg, bg, layer), c('light', fg, bg, layer)
        mark = lambda v: f'{v:.2f}' + ('' if v >= mn or mn == 0 else ' FAIL')
        fails += (d < mn) + (l < mn)
        print(f'| {lab} | {mark(d)} | {mark(l)} |')
print('\nfails:', fails)
