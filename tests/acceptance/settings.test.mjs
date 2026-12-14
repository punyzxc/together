import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import { spawnSync } from 'node:child_process';

const root = new URL('../../', import.meta.url);
const read = (path) => readFile(new URL(path, root), 'utf8');
const fixture = async (path) => JSON.parse(await read(path));
const clone = (value) => structuredClone(value);

test('the settings validation command succeeds', () => {
  const result = spawnSync(process.execPath, ['contracts/validate-settings.mjs'], { cwd: root, encoding: 'utf8' });
  assert.equal(result.status, 0, result.stderr || result.stdout);
});

test('the contract documents location, atomic write, migration and recovery', async () => {
  const doc = await read('contracts/settings.md');
  for (const term of [
    '%APPDATA%\\Together\\settings.json', 'CardAppearance', 'CardPlacement', 'version',
    'process_name', 'window_class', 'sources', 'regions', 'cards', 'layouts', 'hotkeys',
    'performance_mode', 'theme', 'autostart', 'tray', 'privacy', 'eco', 'balanced', 'quality',
    '15', '30', '60',
  ]) assert.ok(doc.includes(term), `missing ${term}`);
  for (const term of [/atomic|атомарн/i, /rename|переименова/i, /temp|временн/i, /migrat|миграци/i, /backup|бэкап|резервн/i, /default|умолчани/i, /title|заголов/i, /0\.\.1|от 0 до 1/i]) {
    assert.match(doc, term);
  }
});

test('the schema reuses CardAppearance by reference and is closed', async () => {
  const text = await read('contracts/settings.schema.json');
  assert.match(text, /appearance\.schema\.json#\/\$defs\/CardAppearance/);
  assert.equal(JSON.parse(text).additionalProperties, false);
});

test('valid examples pass and invalid examples fail', async () => {
  const { validateSettings } = await import('../../contracts/validate-settings.mjs');
  const valid = (await readdir(new URL('contracts/examples/settings/', root))).filter((n) => n.endsWith('.json'));
  const invalid = (await readdir(new URL('contracts/examples/settings/invalid/', root))).filter((n) => n.endsWith('.json'));
  assert.ok(valid.includes('minimal.json') && valid.includes('two-cards.json'));
  for (const name of ['unknown-field', 'region-out-of-range', 'match-by-title', 'autostart-type', 'future-version']) {
    assert.ok(invalid.includes(`${name}.json`), name);
  }
  for (const name of valid) assert.equal(validateSettings(await fixture(`contracts/examples/settings/${name}`)), true, name);
  for (const name of invalid) assert.equal(validateSettings(await fixture(`contracts/examples/settings/invalid/${name}`)), false, name);
});

test('defaults: autostart off, balanced 30 FPS, no telemetry', async () => {
  const { validateSettings, FPS } = await import('../../contracts/validate-settings.mjs');
  const minimal = await fixture('contracts/examples/settings/minimal.json');
  assert.equal(minimal.autostart, false);
  assert.equal(minimal.performance_mode, 'balanced');
  assert.deepEqual(FPS, { eco: 15, balanced: 30, quality: 60 });
  assert.equal(validateSettings({ ...minimal, autostart: 'false' }), false);
  assert.equal(validateSettings({ ...minimal, performance_mode: 'ultra' }), false);
});

test('mutations of a valid file are rejected', async () => {
  const { validateSettings } = await import('../../contracts/validate-settings.mjs');
  const base = await fixture('contracts/examples/settings/two-cards.json');
  assert.equal(validateSettings(base), true);
  const mutate = (fn) => { const s = clone(base); fn(s); return s; };
  for (const [label, bad] of Object.entries({
    version0: mutate((s) => { s.version = 0; }),
    version2: mutate((s) => { s.version = 2; }),
    titleMatch: mutate((s) => { s.sources[0].match.window_title = 'x'; }),
    titleAsClass: mutate((s) => { s.sources[0].match.window_class = 'Some Title - App'; }),
    pathAsProcess: mutate((s) => { s.sources[0].match.process_name = 'C:\\Apps\\app.exe'; }),
    emptyMatch: mutate((s) => { delete s.sources[0].match.window_class; }),
    negativeRect: mutate((s) => { s.regions[0].rect.x = -0.1; }),
    overflowRect: mutate((s) => { s.regions[0].rect.w = 1.1; }),
    spillRect: mutate((s) => { s.regions[0].rect.x = 0.8; s.regions[0].rect.w = 0.5; }),
    zeroRect: mutate((s) => { s.regions[0].rect.h = 0; }),
    danglingSource: mutate((s) => { s.regions[0].source_id = 'nope'; }),
    danglingRegion: mutate((s) => { s.cards[0].region_id = 'nope'; }),
    danglingCard: mutate((s) => { s.layouts[0].card_ids.push('nope'); }),
    duplicateId: mutate((s) => { s.cards[1].id = s.cards[0].id; }),
    badAppearance: mutate((s) => { s.cards[0].appearance.shape = 'star'; }),
    appearanceExtra: mutate((s) => { s.cards[0].appearance.shader = 'x'; }),
    placementExtra: mutate((s) => { s.cards[0].placement.code = 'x'; }),
    badOpacity: mutate((s) => { s.cards[0].placement.window_opacity = 2; }),
    badHotkey: mutate((s) => { s.hotkeys.toggle_click_through = 'run calc'; }),
    badTheme: mutate((s) => { s.theme = 'neon'; }),
    trayType: mutate((s) => { s.tray.close_to_tray = 'yes'; }),
    privacyExtra: mutate((s) => { s.privacy.telemetry = true; }),
    savesFrames: mutate((s) => { s.privacy.save_frames = true; }),
    topExtra: mutate((s) => { s.token = 'x'; }),
  })) assert.equal(validateSettings(bad), false, label);
});

test('examples contain no personal data, titles or absolute paths', async () => {
  const dir = 'contracts/examples/settings/';
  const names = [
    ...(await readdir(new URL(dir, root))).filter((n) => n.endsWith('.json')).map((n) => dir + n),
    ...(await readdir(new URL(`${dir}invalid/`, root))).filter((n) => n.endsWith('.json')).map((n) => `${dir}invalid/${n}`),
  ];
  for (const name of names) {
    const text = await read(name);
    assert.doesNotMatch(text, /[A-Za-z]:[\\/]|\\\\|\/Users\/|\/home\/|@/, name);
  }
});
