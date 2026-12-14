// An owned, ephemeral browser per mission. No connection to a personal browser/CDP port.
import { chromium } from 'playwright';
import { StringDecoder } from 'node:string_decoder';
import { pathToFileURL } from 'node:url';

export function validate(plan) {
  if (!plan || !Array.isArray(plan.steps) || plan.steps.length < 1 || plan.steps.length > 20) throw Error('plan: 1..20 steps required');
  for (const step of plan.steps) {
    if (!step || !['goto', 'observe', 'click', 'fill', 'expect_text', 'expect_url'].includes(step.action)) throw Error('unsupported action');
    if (step.action === 'goto') {
      const url = new URL(step.url);
      if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) throw Error('HTTP(S) URL without credentials required');
    }
    if (['click', 'fill', 'expect_text'].includes(step.action)) {
      if (typeof step.selector !== 'string' && !(typeof step.role === 'string' && typeof step.name === 'string')) throw Error('selector or role+name required');
      if ((step.selector ?? '').length > 512 || (step.name ?? '').length > 160) throw Error('locator too long');
    }
    if (['fill', 'expect_text'].includes(step.action) && (typeof step.text !== 'string' || step.text.length > 1024)) throw Error('bounded text required');
    if (step.action === 'expect_url' && (typeof step.url !== 'string' || !['http:', 'https:'].includes(new URL(step.url).protocol))) throw Error('expected HTTP(S) URL required');
  }
  return plan;
}

async function observe(page) {
  const elements = await page.locator('button,a[href],input,select,textarea,[role]').evaluateAll(nodes => nodes.filter(n => n.getClientRects().length).slice(0, 30).map(n => ({
    role: (n.getAttribute('role') || ({ BUTTON: 'button', A: 'link', SELECT: 'combobox', TEXTAREA: 'textbox' }[n.tagName]) || (n.type === 'checkbox' ? 'checkbox' : 'textbox')).slice(0, 32),
    name: n.type === 'password' ? '(password field)' : (n.getAttribute('aria-label') || (n.getAttribute('aria-labelledby') || '').split(' ').map(id => document.getElementById(id)?.textContent || '').join(' ').trim() || [...(n.labels || [])].map(l => l.textContent).join(' ') || n.innerText || '').trim().slice(0, 80),
    disabled: !!n.disabled, password: n.type === 'password',
  })));
  return { origin: new URL(page.url()).origin, title: (await page.title()).slice(0, 160), ready: await page.evaluate(() => document.readyState), elements,
    limits: '30 visible DOM candidates; approximate accessible names, not a full accessibility tree. Values/cookies/storage omitted.' };
}

function bounded(value) {
  return Buffer.byteLength(JSON.stringify(value)) <= 12000 ? value : { id: value.id, ok: false, taskVerified: false, code: 'browser.output-limit', hint: 'Observation exceeded the bounded response. Effects may have occurred; inspect rather than replaying actions.' };
}

// One owned context across turns; never exposes the Browser/Context object over IPC.
export async function createSession(options = {}, launchOptions = {}) {
  const browser = await chromium.launch({ headless: options.visible !== true, chromiumSandbox: true, ...launchOptions });
  let context;
  try {
    context = await browser.newContext({ acceptDownloads: false, serviceWorkers: 'block' });
    const page = await context.newPage();
    page.setDefaultTimeout(5000);
    page.on('dialog', dialog => dialog.dismiss().catch(() => {}));
    const state = { pageErrors: 0, requestFailures: 0, httpStatus: null };
    page.on('pageerror', () => state.pageErrors++);
    page.on('requestfailed', () => state.requestFailures++);
    let closed = false, busy = false;
    return {
      async execute(plan) {
        validate(plan);
        if (closed || busy) throw Error('session closed or busy');
        busy = true;
        try { return await executePage(page, plan, state); } finally { busy = false; }
      },
      async close() { if (!closed) { closed = true; try { await context.close(); } finally { await browser.close(); } } },
    };
  } catch (error) { try { await context?.close(); } finally { await browser.close(); } throw error; }
}

async function executePage(page, plan, state) {
  const steps = [];
  let httpStatus = state.httpStatus, snapshot = null;
    for (let index = 0; index < plan.steps.length; index++) {
      const step = plan.steps[index];
      const locator = () => typeof step.selector === 'string' ? page.locator(step.selector) : page.getByRole(step.role, { name: step.name, exact: true });
      try {
        let verified = false;
        switch (step.action) {
          case 'goto': { const response = await page.goto(step.url, { waitUntil: 'domcontentloaded', timeout: 15000 }); httpStatus = response?.status() ?? null; state.httpStatus = httpStatus; if (httpStatus >= 400) throw Error('http'); verified = true; break; }
          case 'observe': snapshot = await observe(page); verified = true; break;
          case 'click': await locator().click(); break;
          case 'fill': await locator().fill(step.text); break;
          case 'expect_text': await locator().filter({ hasText: step.text }).waitFor({ state: 'visible' }); verified = true; break;
          case 'expect_url': await page.waitForURL(url => url.href === new URL(step.url).href); verified = true; break;
        }
        steps.push({ index, action: step.action, state: 'completed', verified });
      } catch {
        steps.push({ index, action: step.action, state: 'failed', verified: false, hint: 'Check HTTP status, locator uniqueness, visibility, navigation and expected state; no secret-bearing raw error retained.' });
        return { ok: false, steps, httpStatus, pageErrors: state.pageErrors, requestFailures: state.requestFailures, observation: snapshot };
      }
    }
    snapshot = await observe(page);
    return { ok: true, taskVerified: false, steps, httpStatus, pageErrors: state.pageErrors, requestFailures: state.requestFailures, observation: snapshot };
 }

export async function run(plan, launchOptions = {}) {
  validate(plan);
  const session = await createSession(plan, launchOptions);
  try { return bounded(await session.execute(plan)); } finally { await session.close(); }
}

export async function serve(input = process.stdin, output = process.stdout, launchOptions = {}) {
  const session = await createSession({ visible: process.argv.includes('--visible') }, launchOptions);
  const send = value => output.write(JSON.stringify(bounded(value)) + '\n');
  let last = 0, turns = 0, buffer = '';
  const decoder = new StringDecoder('utf8');
  try {
    send({ protocol: 'proxtrace.browser.session.v1', state: 'ready' });
    for await (const chunk of input) {
      buffer += decoder.write(chunk);
      if (Buffer.byteLength(buffer) > 32768) throw Error('input buffer exceeded');
      let newline;
      while ((newline = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, newline); buffer = buffer.slice(newline + 1);
        let id = null;
        try {
          if (Buffer.byteLength(line) > 8192) throw Error('line too large');
          const request = JSON.parse(line); id = request.id;
          if (!Number.isSafeInteger(id) || id <= last || id > 2147483647 || turns >= 128) throw Error('request id must increase; max 128 turns');
          last = id; turns++;
          if (request.close === true) { send({ id, ok: true, state: 'closed' }); return; }
          const result = await session.execute(request);
          send({ id, ...result });
        } catch { send({ id: Number.isSafeInteger(id) ? id : null, ok: false, code: 'browser.invalid-or-failed', hint: 'Use a new increasing id and a valid bounded plan; no raw secret-bearing error retained.' }); }
      }
    }
  } finally { await session.close(); }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    if (process.argv[2] === '--session') { await serve(); } else {
    const plan = JSON.parse(process.argv[2] ?? 'null');
    const options = process.env.PROXTRACE_BROWSER_EXECUTABLE ? { executablePath: process.env.PROXTRACE_BROWSER_EXECUTABLE } : {};
    const result = await run(plan, options);
    process.stdout.write(JSON.stringify(result));
    process.exitCode = result.ok ? 0 : 1;
    }
  } catch {
    process.stdout.write(JSON.stringify({ ok: false, code: 'browser.setup-or-plan', hint: 'Validate the plan; install Playwright and its Chromium (npx playwright install chromium). Use an unprivileged account. No existing browser session is attached.' }));
    process.exitCode = 1;
  }
}
