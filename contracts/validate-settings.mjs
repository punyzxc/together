import { readFileSync, readdirSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { resolve } from 'node:path';

export const FPS = { eco: 15, balanced: 30, quality: 60 };

const here = new URL('./', import.meta.url);
const load = (name) => JSON.parse(readFileSync(new URL(name, here), 'utf8'));
const documents = { 'settings.schema.json': load('settings.schema.json'), 'appearance.schema.json': load('appearance.schema.json') };
const supported = new Set(['$schema', '$defs', '$ref', 'title', 'type', 'properties', 'required', 'additionalProperties', 'const', 'enum', 'minimum', 'maximum', 'exclusiveMinimum', 'pattern', 'items', 'minLength', 'maxLength', 'maxItems', 'oneOf']);

// Resolve "#/$defs/x" within the current document or "file.json#/$defs/x" across documents.
function resolveRef(ref, file) {
  const m = /^([A-Za-z0-9_.-]+\.json)?#\/\$defs\/([^/]+)$/.exec(ref);
  if (!m) throw new Error('Unsupported schema reference');
  const name = m[1] ?? file;
  const target = documents[name]?.$defs?.[m[2]];
  if (!target) throw new Error('Unknown schema reference');
  return { node: target, file: name };
}

function checkSchema(node, file) {
  if (!node || typeof node !== 'object' || Array.isArray(node)) throw new Error('Invalid schema node');
  for (const key of Object.keys(node)) if (!supported.has(key)) throw new Error(`Unsupported schema keyword: ${key}`);
  if (node.$schema && node.$schema !== 'https://json-schema.org/draft/2020-12/schema') throw new Error('Unsupported schema version');
  if (node.$ref) resolveRef(node.$ref, file);
  if ('additionalProperties' in node && node.additionalProperties !== false) throw new Error('Unsupported additionalProperties');
  for (const child of Object.values(node.$defs ?? {})) checkSchema(child, file);
  for (const child of Object.values(node.properties ?? {})) checkSchema(child, file);
  for (const child of node.oneOf ?? []) checkSchema(child, file);
  if (node.items) checkSchema(node.items, file);
}
// Only settings.schema.json is checked for keywords; appearance.schema.json is checked by validate.mjs.
checkSchema(documents['settings.schema.json'], 'settings.schema.json');

function matches(node, value, file) {
  if (node.$ref) {
    const target = resolveRef(node.$ref, file);
    if (!matches(target.node, value, target.file)) return false;
  }
  if (node.oneOf && node.oneOf.filter((c) => matches(c, value, file)).length !== 1) return false;
  if ('const' in node && value !== node.const) return false;
  if (node.enum && !node.enum.includes(value)) return false;
  if (node.type === 'object' && (value === null || typeof value !== 'object' || Array.isArray(value))) return false;
  if (node.type === 'array' && !Array.isArray(value)) return false;
  if (node.type === 'integer' && !Number.isSafeInteger(value)) return false;
  if (node.type === 'number' && (typeof value !== 'number' || !Number.isFinite(value))) return false;
  if (node.type === 'boolean' && typeof value !== 'boolean') return false;
  if (node.type === 'string' && typeof value !== 'string') return false;
  if ('minimum' in node && !(value >= node.minimum)) return false;
  if ('maximum' in node && !(value <= node.maximum)) return false;
  if ('exclusiveMinimum' in node && !(value > node.exclusiveMinimum)) return false;
  if ('minLength' in node && value.length < node.minLength) return false;
  if ('maxLength' in node && value.length > node.maxLength) return false;
  if (node.pattern && !new RegExp(node.pattern).test(value)) return false;
  if ('maxItems' in node && value.length > node.maxItems) return false;
  if (node.items && !value.every((item) => matches(node.items, item, file))) return false;
  if (node.required && !node.required.every((key) => Object.hasOwn(value, key))) return false;
  if (node.properties) {
    for (const [key, item] of Object.entries(value)) {
      if (!Object.hasOwn(node.properties, key)) { if (node.additionalProperties === false) return false; }
      else if (!matches(node.properties[key], item, file)) return false;
    }
  }
  return true;
}

const unique = (items) => new Set(items).size === items.length;

// Rules that JSON Schema cannot express: unique ids, references, rectangle bounds.
function semantic(s) {
  const ids = (list) => list.map((item) => item.id);
  if (![s.sources, s.regions, s.cards, s.layouts].every((list) => unique(ids(list)))) return false;
  const sources = new Set(ids(s.sources));
  const regions = new Set(ids(s.regions));
  const cards = new Set(ids(s.cards));
  if (!s.regions.every((r) => sources.has(r.source_id) && r.rect.x + r.rect.w <= 1 && r.rect.y + r.rect.h <= 1)) return false;
  if (!s.cards.every((c) => regions.has(c.region_id))) return false;
  return s.layouts.every((l) => unique(l.card_ids) && l.card_ids.every((id) => cards.has(id)));
}

export function validateSettings(settings) {
  return matches(documents['settings.schema.json'], settings, 'settings.schema.json') && semantic(settings);
}

function checkExamples(directory, expected) {
  const folder = new URL(`./${directory}/`, import.meta.url);
  const files = readdirSync(folder).filter((name) => name.endsWith('.json'));
  if (!files.length) throw new Error(`${directory}: no JSON examples`);
  let passed = 0;
  for (const file of files) {
    try {
      const raw = readFileSync(new URL(file, folder));
      const valid = validateSettings(JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(raw)));
      if (valid !== expected) throw new Error(valid ? 'unexpected acceptance' : 'unexpected rejection');
      passed++;
    } catch (error) {
      console.error(`${directory}/${file}: ${error.message}`);
      process.exitCode = 1;
    }
  }
  console.log(`${directory}: ${passed}/${files.length} passed`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  checkExamples('examples/settings', true);
  checkExamples('examples/settings/invalid', false);
}
