// Acceptance tests for T-56 (#61): the UX copy deck and the error catalog.
// Run: node --test tests/acceptance/ux-copy.test.mjs (no dependencies).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const root = new URL('../../', import.meta.url);
const read = (path) => readFile(new URL(path, root), 'utf8');

const copyDoc = await read('docs/ux/copy.md');
const errorsDoc = await read('docs/ux/errors.md');

const KEY = /^[a-z][a-z0-9_]*(\.[a-z0-9_]+)+$/;
const cells = (line) => line.trim().replace(/^\|/, '').replace(/\|$/, '').split('|').map((c) => c.trim());
const tableRows = (doc) => doc.split(/\r?\n/).filter((l) => l.trim().startsWith('|'));

// A string row is any table row whose first cell is a backticked dotted key.
function parseStrings(doc, source) {
  const out = [];
  for (const line of tableRows(doc)) {
    const c = cells(line);
    const m = /^`([^`]+)`$/.exec(c[0]);
    if (!m || !KEY.test(m[1])) {
      // A row that looks like a string (4 cells, a known kind) but has a malformed key must not escape the checks.
      const looksLikeString = c.length === 4 && /^(button|badge|menu|label|title|body)$/.test(c[1]);
      assert.ok(!looksLikeString, `${source}: malformed key in row: ${c[0]}`);
      continue;
    }
    assert.equal(c.length, 4, `${source}: row for ${m[1]} must have 4 cells: key, kind, ru, en`);
    out.push({ key: m[1], kind: c[1], ru: c[2], en: c[3], source });
  }
  return out;
}

function parseBudgets(doc) {
  const budgets = {};
  for (const line of tableRows(doc)) {
    const c = cells(line);
    const m = /^`([a-z]+)`$/.exec(c[0]);
    if (m && c.length === 3 && /^\d+$/.test(c[1])) budgets[m[1]] = Number(c[1]);
  }
  return budgets;
}

function parsePlaceholders(doc) {
  const samples = {};
  for (const line of tableRows(doc)) {
    const c = cells(line);
    const name = /^`\{(\w+)\}`$/.exec(c[0]);
    const sample = /^`([^`]+)`$/.exec(c[1] ?? '');
    if (name && sample) samples[name[1]] = sample[1];
  }
  return samples;
}

function parseErrors(doc) {
  const sections = doc.split(/^## /m).slice(1).filter((s) => /^TG-E\d{2} /.test(s));
  return sections.map((s) => {
    const [, code, slug] = /^(TG-E\d{2}) ([a-z_]+)/.exec(s);
    return { code, slug, rows: parseStrings(s, `errors.md ${code}`) };
  });
}

const budgets = parseBudgets(copyDoc);
const samples = parsePlaceholders(copyDoc);
const copyStrings = parseStrings(copyDoc, 'copy.md');
const errors = parseErrors(errorsDoc);
const errorStrings = errors.flatMap((e) => e.rows);
const all = [...copyStrings, ...errorStrings];
const texts = all.flatMap((s) => [
  { key: s.key, lang: 'ru', text: s.ru },
  { key: s.key, lang: 'en', text: s.en },
]);

const placeholdersOf = (text) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
const expand = (text) => text.replace(/\{(\w+)\}/g, (_, name) => samples[name] ?? `{${name}}`);
const length = (text) => [...expand(text)].length;

test('the docs actually contain strings (no vacuous pass)', () => {
  assert.ok(copyStrings.length >= 150, `copy.md has only ${copyStrings.length} strings`);
  assert.ok(errors.length >= 11, `errors.md has only ${errors.length} errors`);
  assert.deepEqual(budgets, { button: 24, badge: 24, menu: 32, label: 40, title: 40, body: 140 });
});

test('every screen and surface from design/v2 has strings', () => {
  const required = [
    'shell.nav.', 'status.', 'onboarding.', 'home.empty.', 'home.', 'sources.', 'regions.',
    'appearance.', 'layouts.', 'settings.', 'about.', 'about.slint.', 'card.toolbar.', 'card.menu.',
    'card.state.', 'tray.', 'clickthrough.',
  ];
  for (const prefix of required) {
    assert.ok(copyStrings.some((s) => s.key.startsWith(prefix)), `no strings for ${prefix}*`);
  }
  for (const key of ['home.empty.title', 'about.slint.title', 'clickthrough.banner.body', 'clickthrough.exit_hint',
    'tray.open', 'tray.cards', 'tray.clickthrough', 'tray.exit', 'card.toolbar.move', 'card.toolbar.pin',
    'card.toolbar.appearance', 'card.toolbar.more', 'card.menu.hide', 'card.menu.remove']) {
    assert.ok(copyStrings.some((s) => s.key === key), `missing ${key}`);
  }
  const onboardingTitles = copyStrings.filter((s) => /^onboarding\.[a-z_]+\.title$/.test(s.key));
  assert.ok(onboardingTitles.length >= 4, 'onboarding needs at least 4 steps');
});

test('the click-through exit hint always names a hotkey', () => {
  for (const key of ['clickthrough.banner.body', 'clickthrough.exit_hint', 'clickthrough.on.toast']) {
    const s = copyStrings.find((x) => x.key === key);
    assert.ok(s.ru.includes('{hotkey}') && s.en.includes('{hotkey}'), `${key} must contain {hotkey}`);
  }
  const fallback = copyStrings.find((x) => x.key === 'clickthrough.fallback.toast');
  assert.ok(fallback.ru.includes('{fallback}') && fallback.en.includes('{fallback}'));
});

test('keys are unique across both docs', () => {
  const seen = new Map();
  for (const s of all) {
    assert.ok(!seen.has(s.key), `duplicate key ${s.key} in ${s.source} and ${seen.get(s.key)}`);
    seen.set(s.key, s.source);
  }
});

test('no key is both a string and a prefix of other keys (nested i18n resources)', () => {
  const keys = new Set(all.map((s) => s.key));
  const clashes = [...keys].filter((k) => [...keys].some((o) => o.startsWith(`${k}.`)));
  assert.deepEqual(clashes, []);
});

test('every key has a known kind and non-empty ru and en text', () => {
  for (const s of all) {
    assert.ok(s.kind in budgets, `${s.key}: unknown kind "${s.kind}"`);
    assert.ok(s.ru.length > 0, `${s.key}: empty ru`);
    assert.ok(s.en.length > 0, `${s.key}: empty en`);
    assert.match(s.ru, /\p{Script=Cyrillic}|^[\p{Script=Latin}\d\s.%{}():;,—–-]+$/u, `${s.key}: ru text is not Russian`);
  }
});

test('placeholders are documented and match between ru and en', () => {
  for (const s of all) {
    assert.deepEqual(placeholdersOf(s.ru), placeholdersOf(s.en), `${s.key}: placeholders differ between ru and en`);
    for (const name of placeholdersOf(s.ru)) assert.ok(name in samples, `${s.key}: undocumented placeholder {${name}}`);
  }
});

test('no string exceeds the length budget of its kind', () => {
  const over = [];
  for (const s of all) {
    for (const lang of ['ru', 'en']) {
      const n = length(s[lang]);
      if (n > budgets[s.kind]) over.push(`${s.key} [${lang}] ${n} > ${budgets[s.kind]} (${s.kind})`);
    }
  }
  assert.deepEqual(over, []);
});

test('the error catalog has the 11 required errors, each with a cause and exactly one action', () => {
  const required = [
    'capture_unsupported', 'source_paused', 'source_lost', 'content_blank', 'gpu_device_lost', 'hotkey_taken',
    'settings_corrupt', 'second_instance', 'monitor_removed', 'detection_low_confidence', 'source_stale',
  ];
  assert.deepEqual(errors.map((e) => e.slug).sort(), [...required].sort());
  assert.equal(new Set(errors.map((e) => e.code)).size, errors.length, 'error codes must be unique');
  const fieldKinds = { title: 'title', cause: 'body', action: 'button' };
  for (const e of errors) {
    const fields = e.rows.map((r) => {
      assert.ok(r.key.startsWith(`error.${e.slug}.`), `${e.code}: key ${r.key} must start with error.${e.slug}.`);
      return r.key.slice(`error.${e.slug}.`.length);
    });
    assert.deepEqual([...fields].sort(), ['action', 'cause', 'title'], `${e.code}: needs exactly one title, cause, action`);
    for (const r of e.rows) assert.equal(r.kind, fieldKinds[r.key.split('.').pop()], `${r.key}: wrong kind`);
    const action = e.rows.find((r) => r.key.endsWith('.action'));
    for (const lang of ['ru', 'en']) {
      assert.ok(!/[,;]| или | and | or /i.test(action[lang]), `${action.key} [${lang}] must be a single action`);
    }
  }
});

// Cyrillic is not covered by \b in JS regex, so word starts use (?<!\p{L}).
const w = (stem) => new RegExp(`(?<!\\p{L})${stem}`, 'iu');
const forbidden = {
  marketing: [
    'лучш', 'революцион', 'невероятн', 'потрясающ', 'идеальн', 'уникальн', 'волшебн', 'магическ', 'супер',
    'лидирующ', 'непревзойд', 'беспрецедент', 'best(?!\\p{L})', 'amazing', 'revolutionary', 'incredible', 'awesome',
    'magic', 'seamless', 'ultimate', 'perfect', 'stunning', 'effortless', 'blazing', 'world-class', 'game-chang',
  ].map(w),
  blame: [
    'вы ошиблись', 'ваша ошибка', 'по вашей вине', 'неправильн', 'неверн', 'некорректн', 'недопустим',
    'your fault', 'you failed', 'you made a mistake', 'wrong', 'invalid', 'illegal',
  ].map(w),
  jargon: [
    'wgc(?!\\p{L})', 'hwnd', 'dxgi', 'direct3d', 'd3d', 'gpu', 'drm', 'api(?!\\p{L})', 'json', 'mutex', 'ipc(?!\\p{L})',
    'шейдер', 'shader', 'драйвер', 'driver', 'click-?through', 'fps(?!\\p{L})', 'readback', 'swapchain',
  ].map(w),
};

test('no marketing superlatives, blame, jargon or exclamation marks', () => {
  const found = [];
  for (const t of texts) {
    const text = t.text.replace(/\{\w+\}/g, ' '); // placeholder names such as {fps} are not user text
    for (const [kind, patterns] of Object.entries(forbidden)) {
      for (const re of patterns) if (re.test(text)) found.push(`${t.key} [${t.lang}] ${kind}: ${re.source}`);
    }
    if (t.text.includes('!')) found.push(`${t.key} [${t.lang}] exclamation mark`);
  }
  assert.deepEqual(found, []);
});

test('«вы» is lowercase inside a sentence', () => {
  const midSentence = /(?<=[\p{Ll},]\s)(Вы|Вас|Вам|Вами|Ваш\p{L}*)(?!\p{L})/u;
  for (const t of texts.filter((x) => x.lang === 'ru')) {
    assert.ok(!midSentence.test(t.text), `${t.key}: capital «Вы» mid-sentence`);
  }
});

test('no personal data: only placeholders for people, no paths, contacts or window titles', () => {
  // Built from character classes like .github/scripts/privacy-check.mjs, so this file holds no sample path.
  const patterns = {
    'user profile path': new RegExp(String.raw`[A-Za-z]:[\\/]Users[\\/]`, 'i'),
    'unix home path': new RegExp(String.raw`/(home|Users)/[A-Za-z]`),
    'drive path': new RegExp(String.raw`(?<![%\p{L}])[A-Za-z]:[\\/]`, 'u'),
    email: /[\w.+-]+@[\w-]+\.[\w.]+/,
    handle: /(^|\s)@[\w.]+/,
    phone: /\+?\d[\d\s()-]{8,}\d/,
    url: /https?:\/\//i,
  };
  const found = [];
  for (const t of texts) {
    for (const [name, re] of Object.entries(patterns)) if (re.test(t.text)) found.push(`${t.key} [${t.lang}] ${name}`);
  }
  assert.deepEqual(found, []);
  // People appear only as the neutral placeholders.
  const self = copyStrings.find((s) => s.key === 'card.label.self');
  const other = copyStrings.find((s) => s.key === 'card.label.participant');
  assert.equal(self.ru, 'Вы');
  assert.equal(other.ru, 'Участник {n}');
  for (const t of texts) {
    const m = t.text.match(/Участник\p{L}*\s+(\S+)/u);
    if (m) assert.match(m[1], /^(\{n\}|\d+)$/, `${t.key}: participant must be numbered`);
  }
});

test('no microphone or camera settings anywhere', () => {
  const settings = copyStrings.filter((s) => s.key.startsWith('settings.') && s.key !== 'settings.privacy.local');
  for (const s of settings) {
    assert.ok(!/микрофон|microphone|веб-камер|webcam/i.test(`${s.ru} ${s.en}`), `${s.key} mentions a device setting`);
  }
});
