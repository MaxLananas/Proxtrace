// An owned, ephemeral browser per mission. No connection to a personal browser/CDP port.
import { chromium } from 'playwright';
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
    role: n.getAttribute('role') || ({ BUTTON: 'button', A: 'link', SELECT: 'combobox', TEXTAREA: 'textbox' }[n.tagName]) || (n.type === 'checkbox' ? 'checkbox' : 'textbox'),
    name: n.type === 'password' ? '(password field)' : (n.getAttribute('aria-label') || (n.getAttribute('aria-labelledby') || '').split(' ').map(id => document.getElementById(id)?.textContent || '').join(' ').trim() || [...(n.labels || [])].map(l => l.textContent).join(' ') || n.innerText || '').trim().slice(0, 80),
    disabled: !!n.disabled, password: n.type === 'password',
  })));
  return { origin: new URL(page.url()).origin, title: (await page.title()).slice(0, 160), ready: await page.evaluate(() => document.readyState), elements,
    limits: '30 visible DOM candidates; approximate accessible names, not a full accessibility tree. Values/cookies/storage omitted.' };
}

export async function run(plan, launchOptions = {}) {
  validate(plan);
  // Fail closed if Playwright cannot use its normal sandbox on Linux. Tests in a
  // root-only container may explicitly supply chromiumSandbox:false; the CLI never does.
  const browser = await chromium.launch({ headless: true, chromiumSandbox: process.platform === 'linux', ...launchOptions });
  let context;
  try {
  context = await browser.newContext({ acceptDownloads: false, serviceWorkers: 'block' });
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  page.on('dialog', dialog => dialog.dismiss().catch(() => {}));
  let pageErrors = 0, requestFailures = 0;
  page.on('pageerror', () => pageErrors++);
  page.on('requestfailed', () => requestFailures++);
  const steps = [];
  let httpStatus = null, snapshot = null;
  try {
    for (let index = 0; index < plan.steps.length; index++) {
      const step = plan.steps[index];
      const locator = () => typeof step.selector === 'string' ? page.locator(step.selector) : page.getByRole(step.role, { name: step.name, exact: true });
      try {
        let verified = false;
        switch (step.action) {
          case 'goto': { const response = await page.goto(step.url, { waitUntil: 'domcontentloaded', timeout: 15000 }); httpStatus = response?.status() ?? null; if (httpStatus >= 400) throw Error('http'); verified = true; break; }
          case 'observe': snapshot = await observe(page); verified = true; break;
          case 'click': await locator().click(); break;
          case 'fill': await locator().fill(step.text); break;
          case 'expect_text': await locator().filter({ hasText: step.text }).waitFor({ state: 'visible' }); verified = true; break;
          case 'expect_url': await page.waitForURL(step.url); verified = true; break;
        }
        steps.push({ index, action: step.action, state: 'completed', verified });
      } catch {
        steps.push({ index, action: step.action, state: 'failed', verified: false, hint: 'Check HTTP status, locator uniqueness, visibility, navigation and expected state; no secret-bearing raw error retained.' });
        return { ok: false, steps, httpStatus, pageErrors, requestFailures, observation: snapshot };
      }
    }
    snapshot = await observe(page);
    return { ok: true, taskVerified: false, steps, httpStatus, pageErrors, requestFailures, observation: snapshot };
  } finally { /* Step scope; browser lifetime is managed outside it. */ }
  } finally { try { await context?.close(); } finally { await browser.close(); } }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const plan = JSON.parse(process.argv[2] ?? 'null');
    const options = process.env.PROXTRACE_BROWSER_EXECUTABLE ? { executablePath: process.env.PROXTRACE_BROWSER_EXECUTABLE } : {};
    const result = await run(plan, options);
    process.stdout.write(JSON.stringify(result));
    process.exitCode = result.ok ? 0 : 1;
  } catch {
    process.stdout.write(JSON.stringify({ ok: false, code: 'browser.setup-or-plan', hint: 'Validate the plan; install Playwright and its Chromium (npx playwright install chromium). Use an unprivileged account. No existing browser session is attached.' }));
    process.exitCode = 1;
  }
}
