import { readFileSync, readdirSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { resolve } from 'node:path';

const schema = JSON.parse(readFileSync(new URL('./appearance.schema.json', import.meta.url), 'utf8'));
const byteLimits = { 'appearance.update': 4096, 'reaction.send': 512 };
const supported = new Set(['$schema', '$defs', '$ref', 'oneOf', 'type', 'properties', 'required', 'additionalProperties', 'const', 'enum', 'minimum', 'maximum', 'pattern']);

// Check every schema node up front, including branches no input reaches.
function checkSchema(node) {
  if (!node || typeof node !== 'object' || Array.isArray(node)) throw new Error('Invalid schema node');
  for (const key of Object.keys(node)) if (!supported.has(key)) throw new Error(`Unsupported schema keyword: ${key}`);
  if (node.$schema && node.$schema !== 'https://json-schema.org/draft/2020-12/schema') throw new Error('Unsupported schema version');
  if (node.$ref && !/^#\/\$defs\/[^/]+$/.test(node.$ref)) throw new Error('Unsupported schema reference');
  if (node.type && !['object', 'integer', 'number', 'boolean', 'string'].includes(node.type)) throw new Error('Unsupported schema type');
  if ('additionalProperties' in node && node.additionalProperties !== false) throw new Error('Unsupported additionalProperties');
  for (const child of Object.values(node.$defs ?? {})) checkSchema(child);
  for (const child of Object.values(node.properties ?? {})) checkSchema(child);
  for (const child of node.oneOf ?? []) checkSchema(child);
}
checkSchema(schema);

function matches(node, value) {
  if (node.$ref) {
    const target = schema.$defs[node.$ref.slice('#/$defs/'.length)];
    if (!target) throw new Error('Unknown schema reference');
    if (!matches(target, value)) return false;
  }
  if (node.oneOf && node.oneOf.filter((child) => matches(child, value)).length !== 1) return false;
  if ('const' in node && value !== node.const) return false;
  if (node.enum && !node.enum.includes(value)) return false;
  if (node.type === 'object' && (value === null || typeof value !== 'object' || Array.isArray(value))) return false;
  if (node.type === 'integer' && !Number.isSafeInteger(value)) return false;
  if (node.type === 'number' && (typeof value !== 'number' || !Number.isFinite(value))) return false;
  if (node.type === 'boolean' && typeof value !== 'boolean') return false;
  if (node.type === 'string' && typeof value !== 'string') return false;
  if ('minimum' in node && !(value >= node.minimum)) return false;
  if ('maximum' in node && !(value <= node.maximum)) return false;
  if (node.pattern && !new RegExp(node.pattern).test(value)) return false;
  if (node.required && !node.required.every((key) => Object.hasOwn(value, key))) return false;
  if (node.properties) {
    for (const [key, item] of Object.entries(value)) {
      if (!Object.hasOwn(node.properties, key)) { if (node.additionalProperties === false) return false; }
      else if (!matches(node.properties[key], item)) return false;
    }
  }
  return true;
}

export function validateEvent(event) {
  return matches(schema, event)
    && Buffer.byteLength(JSON.stringify(event), 'utf8') <= byteLimits[event.type];
}

function validateExample(raw) {
  if (raw.length > Math.max(...Object.values(byteLimits))) return false;
  const event = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(raw));
  return validateEvent(event) && raw.length <= byteLimits[event.type];
}

function checkExamples(directory, expected) {
  const folder = new URL(`./${directory}/`, import.meta.url);
  const files = readdirSync(folder).filter((name) => name.endsWith('.json'));
  if (!files.length) throw new Error(`${directory}: no JSON examples`);

  let passed = 0;
  for (const file of files) {
    try {
      const valid = validateExample(readFileSync(new URL(file, folder)));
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
  checkExamples('examples', true);
  checkExamples('examples/invalid', false);
}
