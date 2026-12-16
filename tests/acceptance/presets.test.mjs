import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { validateEvent } from '../../contracts/validate.mjs';

const dir = new URL('../../contracts/presets/', import.meta.url);
const schema = JSON.parse(readFileSync(new URL('../../contracts/appearance.schema.json', import.meta.url), 'utf8'));
const index = JSON.parse(readFileSync(new URL('index.json', dir), 'utf8'));
const files = readdirSync(dir).filter((n) => n.endsWith('.json') && n !== 'index.json').sort();
const load = (n) => JSON.parse(readFileSync(new URL(n, dir), 'utf8'));
const presets = files.map((n) => [n, load(n)]);
const props = schema.$defs.CardAppearance.properties;

test('there are 8-12 presets', () => {
  assert.ok(files.length >= 8 && files.length <= 12, String(files.length));
});

test('every preset is valid against the appearance schema and has no placement', () => {
  for (const [n, p] of presets) {
    assert.deepEqual(Object.keys(p).sort(), ['appearance', 'id', 'names', 'version'], n);
    assert.equal(p.id + '.json', n);
    assert.ok(Number.isInteger(p.version) && p.version >= 1, n);
    assert.ok(p.names.ru && p.names.en && Object.keys(p.names).length === 2, n);
    assert.equal(validateEvent({ version: 1, type: 'appearance.update', participant_id: 1, appearance: p.appearance }), true, n);
  }
});

test('ids are unique', () => {
  const ids = presets.map(([, p]) => p.id);
  assert.equal(new Set(ids).size, ids.length);
});

test('index.json lists every file exactly once in a stable order', () => {
  assert.equal(index.version, 1);
  const listed = index.presets.map((e) => e.file);
  assert.equal(new Set(listed).size, listed.length);
  assert.deepEqual([...listed].sort(), files);
  for (const e of index.presets) {
    const p = load(e.file);
    assert.equal(e.id, p.id);
    assert.deepEqual(e.names, p.names);
  }
});

test('frame, filter and shape values exist in the schema enums', () => {
  for (const [n, { appearance: a }] of presets) {
    for (const k of ['frame', 'filter', 'shape', 'preset_id']) assert.ok(props[k].enum.includes(a[k]), `${n}.${k}`);
  }
});

test('no executable or remote fields', () => {
  for (const [n] of presets) {
    const text = readFileSync(new URL(n, dir), 'utf8');
    assert.doesNotMatch(text, /https?:|file:|data:|javascript:|<script|[A-Za-z]:\\|\/Users\//i, n);
    assert.doesNotMatch(text, /"(url|src|href|code|script|shader|placement|position|size|monitor)"/i, n);
  }
});
