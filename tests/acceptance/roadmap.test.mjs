import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const read = name => readFile(new URL('../../' + name, import.meta.url), 'utf8');
const roadmap = await read('ROADMAP.md');
const tasks = await read('TASKS.md');

test('each delivery milestone leads to numbered tasks with an owner and exit criteria', () => {
  const blocks = tasks.split(/^## (?=\d+\. )/m).slice(1);
  assert.equal(blocks.length, 12);
  const steps = [];
  for (const [i, block] of blocks.entries()) {
    const id = i + 1;
    assert.ok(block.startsWith(id + '. '));
    assert.ok(roadmap.includes('TASKS.md#step-' + id + ')'));
    assert.ok(tasks.includes('<a id="step-' + id + '"></a>'));
    assert.match(block, /Ответственные/);
    assert.match(block, /\*\*Выход\*\*/);
    const ids = [...block.matchAll(/^- \[[ x]\] \*\*(\d+\.\d+)\b/gm)].map(m => m[1]);
    assert.ok(ids.length >= 2);
    assert.deepEqual(ids, ids.map((_, j) => id + '.' + (j + 1)));
    steps.push(...ids);
  }
  assert.equal(steps.length, 52);
  for (let phase = 0; phase <= 7; phase++) assert.ok(roadmap.includes('Phase ' + phase));
  assert.match(tasks, /## Архив/);
});

test('issue references resolve to the same GitHub number and preserve the original backlog', () => {
  const links = new Set();
  for (const [, id, target] of tasks.matchAll(/^\[#(\d+)\]: https:\/\/github\.com\/punyzxc\/together\/issues\/(\d+)\s*$/gm)) {
    assert.equal(id, target);
    assert.ok(!links.has(id), 'duplicate #' + id);
    links.add(id);
  }
  const used = new Set([...tasks.matchAll(/\[#(\d+)\](?!:)/g)].map(m => m[1]));
  assert.deepEqual(links, used);
  // Snapshot at publication. Excludes PRs and crew questions.
  for (const id of [1,3,4,5,6,7,8,9,10,11,12,13,14,15,17,18,19,20,21,22,23,24,25,26,27,28,29,30,36,37,38,39,40]) {
    assert.ok(used.has(String(id)), 'missing #' + id);
  }
  assert.match(tasks, /предложени/i);
});

test('local verification and production recovery are explicit', () => {
  for (const term of ['без GitHub Actions', 'Windows', 'crew check', 'crew-guard', 'crew task promote',
    'crew task sweep', 'Слияние выполняет владелец', 'SHA-256', 'откат', 'приватност', 'VRAM', 'остановить распространение']) {
    assert.ok((roadmap + tasks).includes(term), 'missing ' + term);
  }
  assert.doesNotMatch(roadmap + tasks, /разблокировать GitHub Actions|устраняет ограничение биллинга/i);
});
