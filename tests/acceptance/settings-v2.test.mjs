import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { validateSettings } from '../../contracts/validate-settings.mjs';

const root = new URL('../../', import.meta.url);
const fixture = async (path) => JSON.parse(await readFile(new URL(path, root), 'utf8'));
const full = () => fixture('contracts/examples/settings/two-cards.json');
const change = (base, fn) => { const s = structuredClone(base); fn(s); return s; };

test('minimal example carries the v2 defaults', async () => {
  const s = await fixture('contracts/examples/settings/minimal.json');
  assert.equal(s.version, 2);
  assert.equal(s.theme, 'system');
  assert.deepEqual(s.ui, { language: 'system', subtitle_space: true, same_look: true, reduce_motion: 'system' });
  assert.equal(s.privacy.auto_show, false);
  assert.equal(s.privacy.hide_from_capture, true);
});

test('decor accepts null or a short lowercase id', async () => {
  const base = await full();
  for (const value of [null, 'a', 'cat-ears', `a${'b'.repeat(31)}`]) {
    assert.equal(validateSettings(change(base, (s) => { s.cards[0].decor = { frame: value, mask: value }; })), true, String(value));
  }
  for (const value of ['', '1a', '-a', 'Cat', 'a_b', `a${'b'.repeat(32)}`, 5]) {
    assert.equal(validateSettings(change(base, (s) => { s.cards[0].decor.frame = value; })), false, String(value));
    assert.equal(validateSettings(change(base, (s) => { s.cards[0].decor.mask = value; })), false, String(value));
  }
});

test('v2 fields are required, typed and closed; v1 and v3 are not accepted', async () => {
  const base = await full();
  for (const [label, edit] of Object.entries({
    version1: (s) => { s.version = 1; },
    version3: (s) => { s.version = 3; },
    noUi: (s) => { delete s.ui; },
    uiExtra: (s) => { s.ui.x = 1; },
    language: (s) => { s.ui.language = 'de'; },
    subtitle: (s) => { s.ui.subtitle_space = 'yes'; },
    sameLook: (s) => { delete s.ui.same_look; },
    motion: (s) => { s.ui.reduce_motion = false; },
    noAutoShow: (s) => { delete s.privacy.auto_show; },
    noHide: (s) => { delete s.privacy.hide_from_capture; },
    noDecor: (s) => { delete s.cards[0].decor; },
    noMask: (s) => { delete s.cards[0].decor.mask; },
    decorExtra: (s) => { s.cards[0].decor.x = null; },
    savesFrames: (s) => { s.privacy.save_frames = true; },
    telemetry: (s) => { s.privacy.send_telemetry = true; },
  })) assert.equal(validateSettings(change(base, edit)), false, label);
});
