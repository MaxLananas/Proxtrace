import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { pathToFileURL } from 'node:url';
import { Readable, Writable } from 'node:stream';
import { run, validate, serve } from './mission.mjs';

test('plans fail closed before launching a browser', () => {
  for (const plan of [null, { steps: [] }, { steps: [{ action: 'goto', url: 'file:///secret' }] }, { steps: [{ action: 'evaluate' }] }, { steps: [{ action: 'fill' }] }]) assert.throws(() => validate(plan));
});

test('real browser navigates, fills, clicks and verifies; failure is not success', { skip: !process.env.PX_BROWSER_TESTS && !process.env.PX_TEST_CHROMIUM_MODULE }, async () => {
  let options = {};
  if (process.env.PX_TEST_CHROMIUM_MODULE) {
    const { default: chromium } = await import(pathToFileURL(process.env.PX_TEST_CHROMIUM_MODULE));
    options = { executablePath: await chromium.executablePath(), args: chromium.args, chromiumSandbox: false };
  }
  const server = createServer((req, res) => {
    if (req.url === '/missing') { res.writeHead(404); res.end('missing'); return; }
    res.setHeader('Content-Type', 'text/html; charset=utf-8');
    res.end('<title>Mission fixture</title><label>Name<input id="name"></label><label>Password<input type="password" value="private-cookie-like-value"></label><button onclick="document.querySelector(\'#result\').textContent=\'Ready \'+document.querySelector(\'#name\').value">Continue</button><p id="result">Waiting</p>');
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const url = `http://127.0.0.1:${server.address().port}`;
  try {
    const result = await run({ steps: [
      { action: 'goto', url }, { action: 'observe' },
      { action: 'fill', role: 'textbox', name: 'Name', text: 'Ada' },
      { action: 'click', role: 'button', name: 'Continue' },
      { action: 'expect_text', selector: '#result', text: 'Ready' },
      { action: 'expect_url', url: url + '/' },
    ] }, options);
    assert.equal(result.ok, true);
    assert.equal(result.steps[3].verified, false);
    assert.equal(result.steps[4].verified, true);
    assert.equal(result.taskVerified, false);
    assert.equal(result.observation.ready, 'complete');
    assert(!JSON.stringify(result).includes('private-cookie-like-value'));
    assert(!JSON.stringify(result).includes('Ada'));
    const missing = await run({ steps: [{ action: 'goto', url: url + '/missing' }] }, options);
    assert.equal(missing.ok, false);
    assert.equal(missing.httpStatus, 404);
    const notVerified = await run({ steps: [{ action: 'goto', url }, { action: 'expect_text', selector: '#result', text: 'Not present' }] }, options);
    assert.equal(notVerified.ok, false);
    assert.equal(notVerified.steps[1].state, 'failed');
    assert.equal(notVerified.steps[1].verified, false);
    const requests = [
      { id: 1, steps: [{ action: 'goto', url }, { action: 'fill', selector: '#name', text: 'Ada' }] },
      { id: 2, steps: [{ action: 'click', role: 'button', name: 'Continue' }, { action: 'expect_text', selector: '#result', text: 'Ready Ada' }] },
      { id: 2, steps: [{ action: 'observe' }] },
      { id: 3, close: true },
    ];
    let output = '';
    const sink = new Writable({ write(chunk, encoding, done) { output += chunk.toString(); done(); } });
    await serve(Readable.from([Buffer.from(requests.map(r => JSON.stringify(r)).join('\n')+'\n')]), sink, options);
    const replies = output.trim().split('\n').map(line => JSON.parse(line));
    assert.equal(replies[0].state, 'ready');
    assert.equal(replies[1].ok, true);
    assert.equal(replies[2].ok, true); // State survived two distinct turns.
    assert.equal(replies[2].steps[1].verified, true);
    assert.equal(replies[3].ok, false); // Duplicate request id is never replayed.
    assert.equal(replies[4].state, 'closed');
  } finally { await new Promise(resolve => server.close(resolve)); }
});
