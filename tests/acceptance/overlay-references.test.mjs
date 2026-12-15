import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const folder = new URL('../../design/references/overlays/', import.meta.url);
const read = (name, format = 'utf8') => readFile(new URL(name, folder), format);

for (const [demo, other] of [['Together.html', 'Game.html'], ['Game.html', 'Together.html']]) {
  test(demo + ' links to the other demo and bundles its assets and license', async () => {
    const html = await read(demo);
    assert.ok(html.includes('href="' + other + '"'));
    assert.doesNotMatch(html, /(?:src\s*=\s*["']|url\(["']?|@import\s+["'])(?:https?:)?\/\//i);
    assert.equal(html.match(/data:image\/jpeg;base64,/g)?.length, 3);
    assert.equal(html.match(/data:font\/woff2;base64,/g)?.length, 2);
    assert.match(html, /SIL OPEN FONT LICENSE Version 1\.1/i);
    const guide = await read('README.md');
    for (const [url] of html.matchAll(/https:\/\/www\.pexels\.com\/photo\/[^\s]+/g)) {
      assert.ok(guide.includes(url), url);
    }
  });
}

test('the handoff embeds all five screenshots and explains scope and controls', async () => {
  const guide = await read('README.md');
  const embedded = [...guide.matchAll(/!\[.+?\]\(([^)]+\.png)\)/g)].map(m => m[1]);
  for (const file of ['design.png', 'Light.png', 'Cinema.png', 'Game.png', 'Playing.png']) {
    assert.ok(embedded.includes(file), file);
    const bytes = await read(file, null);
    assert.equal(bytes.subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
    assert.ok(bytes.readUInt32BE(16) >= 1280 && bytes.readUInt32BE(20) >= 720);
  }
  for (const term of ['Esc', 'Shift + Ё', 'эксклюзивн', 'Inter']) assert.ok(guide.includes(term), term);
  assert.equal(new Set(guide.match(/https:\/\/www\.pexels\.com\/photo\/[^)]+/g)).size, 4);
});
