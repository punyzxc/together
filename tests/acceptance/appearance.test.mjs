import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { spawnSync } from 'node:child_process';

const root = new URL('../../', import.meta.url);
const read = (path) => readFile(new URL(path, root), 'utf8');
const fixture = async (path) => JSON.parse(await read(path));

test('the example validation command succeeds', () => {
  const result = spawnSync(process.execPath, ['contracts/validate.mjs'], { cwd: root, encoding: 'utf8' });
  assert.equal(result.status, 0, result.stderr || result.stdout);
});

test('the contract documents appearance, placement and sync safety', async () => {
  const doc = await read('contracts/appearance.md');
  for (const term of ['CardAppearance', 'CardPlacement', 'appearance.update', 'reaction.send', 'version', '4096', '512']) {
    assert.ok(doc.includes(term), `missing ${term}`);
  }
  for (const term of [/position|позици/i, /size|размер/i, /monitor|монитор/i, /opacity|прозрачност/i, /click.through/i, /z.order/i, /lock|блокиров/i, /performance|производительност/i, /accessibility|доступност/i, /shader|шейдер/i, /code|код/i, /local.only|локальн/i, /disable|отключ/i]) {
    assert.match(doc, term);
  }
});

test('validator accepts both valid events and rejects unsafe or malformed input', async () => {
  const { validateEvent } = await import('../../contracts/validate.mjs');
  const appearance = await fixture('contracts/examples/appearance-update.json');
  const reaction = await fixture('contracts/examples/reaction-send.json');
  assert.equal(validateEvent(appearance), true);
  assert.equal(validateEvent(reaction), true);
  for (const name of ['placement', 'shader', 'version', 'bounds']) {
    assert.equal(validateEvent(await fixture(`contracts/examples/invalid/${name}.json`)), false, name);
  }
  for (const field of [
    'placement', 'position', 'size', 'monitor', 'window_opacity', 'click_through',
    'z_order', 'locked', 'performance_mode', 'accessibility', 'shader', 'code',
  ]) {
    assert.equal(validateEvent({ ...appearance, [field]: 1 }), false, field);
    assert.equal(validateEvent({
      ...appearance, appearance: { ...appearance.appearance, [field]: 1 },
    }), false, field);
  }
  for (const bad of [
    { ...appearance, appearance: { ...appearance.appearance, shape: 'unknown' } },
    { ...appearance, appearance: { ...appearance.appearance, preset_id: '../file' } },
    { ...appearance, appearance: { ...appearance.appearance, border_color: 'red' } },
    { ...appearance, appearance: { ...appearance.appearance, shadow: 1 } },
    { ...reaction, reaction: 'unknown' },
    { ...reaction, type: 'appearance.update' },
    { ...reaction, version: undefined },
    { ...appearance, appearance: { ...appearance.appearance, x: 42 } },
    { ...appearance, appearance: { ...appearance.appearance, code: 'run()' } },
    { ...appearance, appearance: { ...appearance.appearance, shader: 'source' } },
    { ...appearance, appearance: { ...appearance.appearance, version: 2 } },
    { ...appearance, appearance: { ...appearance.appearance, intensity: 1.1 } },
    { ...appearance, participant_id: 65536 },
    { ...reaction, target: -1 },
    { ...reaction, target: 1.5 },
    { ...reaction, extra: 'x'.repeat(512) },
  ]) assert.equal(validateEvent(bad), false, JSON.stringify(bad));
});
