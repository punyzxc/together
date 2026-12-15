import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const read = p => JSON.parse(readFileSync(new URL(p, import.meta.url), 'utf8'));
const schema = read('../../contracts/sync.schema.json');
const appearance = read('../../contracts/appearance.schema.json');
const supported = new Set(['$schema', '$defs', '$ref', 'oneOf', 'type', 'properties', 'required', 'additionalProperties', 'const', 'enum', 'minimum', 'maximum', 'pattern']);
function checkSchema(node) {
  assert.ok(node && typeof node === 'object' && !Array.isArray(node));
  for (const key of Object.keys(node)) assert.ok(supported.has(key), `unsupported keyword ${key}`);
  if (node.$ref) assert.ok(['appearance.schema.json#/$defs/CardAppearance', 'appearance.schema.json#/oneOf/1/properties/reaction', '#/$defs/CardAppearance', '#/$defs/slot'].includes(node.$ref));
  for (const child of Object.values(node.$defs ?? {})) checkSchema(child);
  for (const child of Object.values(node.properties ?? {})) checkSchema(child);
  for (const child of node.oneOf ?? []) checkSchema(child);
}
checkSchema(schema);
checkSchema(appearance);
function matches(node, value, root = schema) {
  if (node.$ref) {
    const [file, pointer] = node.$ref.split('#');
    const base = file ? appearance : root;
    return matches(pointer.slice(1).split('/').reduce((v,k)=>v[k],base), value, base);
  }
  if (node.oneOf && node.oneOf.filter(n=>matches(n,value,root)).length !== 1) return false;
  if ('const' in node && node.const !== value) return false;
  if (node.enum && !node.enum.includes(value)) return false;
  if (node.type === 'object' && (!value || typeof value !== 'object' || Array.isArray(value))) return false;
  if (node.type === 'integer' && !Number.isSafeInteger(value)) return false;
  if (node.type === 'number' && (typeof value !== 'number' || !Number.isFinite(value))) return false;
  if (node.type === 'string' && typeof value !== 'string') return false;
  if (node.type === 'boolean' && typeof value !== 'boolean') return false;
  if ('minimum' in node && !(value >= node.minimum)) return false;
  if ('maximum' in node && !(value <= node.maximum)) return false;
  if (node.pattern && !new RegExp(node.pattern).test(value)) return false;
  if (node.required && !node.required.every(k=>Object.hasOwn(value,k))) return false;
  if (node.properties) for (const [k,v] of Object.entries(value)) {
    if (!Object.hasOwn(node.properties,k)) { if (node.additionalProperties === false) return false; }
    else if (!matches(node.properties[k],v,root)) return false;
  }
  return true;
}
function rawValid(raw) {
  const event = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(raw));
  const cap = ['reaction.send', 'session.leave'].includes(event.type) ? 512 : 4096;
  return raw.length <= cap && matches(schema, event);
}
const file = n => readFileSync(new URL(`../../contracts/examples/sync/${n}.json`, import.meta.url));
test('schema examples and raw byte limits', () => {
  for (const name of ['appearance', 'reaction', 'preset', 'leave']) {
    assert.equal(rawValid(file(name)), true, name);
  }
  for (const name of ['oversize', 'unknown', 'code', 'placement']) {
    assert.equal(rawValid(file(name)), false, name);
  }
  const oversized = file('oversize');
  assert.equal(matches(schema, JSON.parse(oversized)), true);
  assert.ok(oversized.length > 512);
  for (const name of ['appearance', 'reaction', 'preset', 'leave']) {
    const raw = file(name);
    const cap = ['reaction', 'leave'].includes(name) ? 512 : 4096;
    for (const size of [cap - 1, cap, cap + 1]) {
      const padding = Buffer.from(' '.repeat(size - raw.length));
      const padded = Buffer.concat([padding, raw]);
      assert.equal(rawValid(padded), size <= cap);
    }
  }
});

test('closed schema rejects invalid slots, versions and T-19 appearance', () => {
  const a = JSON.parse(file('appearance'));
  const r = JSON.parse(file('reaction'));
  const invalid = [
    { ...a, sender: 3 },
    { ...a, seq: 0 },
    { ...a, seq: 9007199254740992 },
    { ...a, appearance: { ...a.appearance, shape: 'unknown' } },
    { ...a, placement: {} },
    { ...r, target: 3 },
    { ...r, reaction: 'unknown' },
    { ...r, type: 'unknown' },
    { ...r, code: 'x' },
    { ...r, version: 2 },
  ];
  for (const event of invalid) assert.equal(matches(schema, event), false);
});

test('contract documents pairing, bounds and refusals', () => {
  const doc = readFileSync(new URL('../../contracts/sync.md', import.meta.url), 'utf8');
  for (const term of ['128', 'Base32', '26', 'пять минут', '4096', '512',
    'P-12', 'version', 'seq', 'шейдер', 'биометр', 'фото', 'кадр', 'отключ']) {
    assert.ok(doc.toLowerCase().includes(term.toLowerCase()), term);
  }
});

test('T-19 projections remain valid for both slots and reject missing or extra fields', async () => {
  const { validateEvent } = await import('../../contracts/validate.mjs');
  for (const name of ['appearance', 'reaction']) {
    for (const slot of [1, 2]) {
      const original = JSON.parse(file(name));
      const sync = { ...original, sender: slot, ...(name === 'appearance' ? { participant_id: slot } : { target: 3 - slot }) };
      assert.equal(matches(schema, sync), true);
      const { sender, seq, ...event } = sync;
      assert.equal(validateEvent(event), true);
      const missing = { ...sync };
      delete missing[name === 'appearance' ? 'appearance' : 'reaction'];
      assert.equal(matches(schema, missing), false);
      assert.equal(matches(schema, { ...sync, extra: true }), false);
      const projectedMissing = { ...event };
      delete projectedMissing[name === 'appearance' ? 'appearance' : 'reaction'];
      assert.equal(validateEvent(projectedMissing), false);
      assert.equal(validateEvent({ ...event, extra: true }), false);
    }
  }
});

test('positional reaction reference still points to the T-19 reaction.send branch', () => {
  const branch = appearance.oneOf[1];
  assert.equal(branch.properties.type.const, 'reaction.send');
  const syncReaction = schema.oneOf.find(branch => branch.properties.type.const === 'reaction.send');
  assert.equal(syncReaction.properties.reaction.$ref, 'appearance.schema.json#/oneOf/1/properties/reaction');
});
