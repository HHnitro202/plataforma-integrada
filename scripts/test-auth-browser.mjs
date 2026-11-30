// Requires a disposable identity_test server, Chromium's debugger and Node 20+.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
const origin = process.env.IDENTITY_TEST_ORIGIN;
const debuggerUrl = process.env.IDENTITY_TEST_CDP;
const bootstrap = process.env.IDENTITY_TEST_ENROLLMENT;
const socketDir = process.env.IDENTITY_TEST_PG_SOCKET;
assert.match(socketDir, /\/multi-user-tools\/socket$/);
function db(sql) {
  return execFileSync('psql', ['-h', socketDir, '-p', '55489', '-U', 'platform_owner', '-d', 'identity_test',
    '-Atq', '-v', 'ON_ERROR_STOP=1', '-c', sql], { encoding: 'utf8' }).trim();
}
assert.match(origin, /^https:\/\/localhost:[0-9]+$/);
assert.match(debuggerUrl, /^http:\/\/127\.0\.0\.1:[0-9]+$/);
assert.match(bootstrap, /^[0-9a-f]{64}$/);

const endpoint = await (await fetch(debuggerUrl + '/json/version')).json();
const socket = new WebSocket(endpoint.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  socket.addEventListener('open', resolve, { once: true });
  socket.addEventListener('error', reject, { once: true });
});
let id = 0;
const pending = new Map();
socket.addEventListener('message', ({ data }) => {
  const { id, result, error } = JSON.parse(data);
  if (!pending.has(id)) return;
  const { resolve, reject, timer } = pending.get(id);
  pending.delete(id);
  clearTimeout(timer);
  if (error) reject(new Error(error.message)); else resolve(result);
});
function rpc(method, params = {}, sessionId) {
  return new Promise((resolve, reject) => {
    const seq = ++id;
    const timer = setTimeout(() => reject(new Error('Chromium timeout in ' + method)), 10000);
    pending.set(seq, { resolve, reject, timer });
    socket.send(JSON.stringify({ id: seq, method, params, sessionId }));
  });
}

async function browser() {
  const { browserContextId } = await rpc('Target.createBrowserContext');
  const { targetId } = await rpc('Target.createTarget', { browserContextId, url: 'about:blank' });
  const { sessionId } = await rpc('Target.attachToTarget', { targetId, flatten: true });
  async function evalPage(expression) {
    const { result, exceptionDetails } = await rpc('Runtime.evaluate', {
      expression, awaitPromise: true, returnByValue: true,
    }, sessionId);
    if (exceptionDetails) throw new Error('Browser expression failed');
    return result.value;
  }
  async function visit(path) {
    await rpc('Page.navigate', { url: origin + path }, sessionId);
    for (let i = 0; i < 75; i++) {
      try {
        const loaded = await evalPage('location.origin === ' + JSON.stringify(origin) + ' && document.readyState === "complete"');
        if (loaded) return;
      } catch {}
      await new Promise(resolve => setTimeout(resolve, 40));
    }
    throw new Error('Navigation did not load ' + path);
  }
  return {
    visit, evalPage,
    post: (path, form) => request(path, { method: 'POST', body: form }),
    async cookies() { return (await rpc('Network.getCookies', { urls: [origin] }, sessionId)).cookies; },
    async clear(name) { await rpc('Network.deleteCookies', { name, url: origin }, sessionId); },
    async call(path, body, csrf) {
      return request(path, { method: 'POST', body, json: true, csrf });
    },
    async get(path) { return request(path, { method: 'GET' }); },
    close: () => rpc('Target.disposeBrowserContext', { browserContextId }),
  };
  async function request(path, options) {
    return evalPage(`(async () => {
      const options = ${JSON.stringify(options)};
      const headers = { 'x-esocial-request': '1' };
      if (options.csrf !== undefined) headers['x-platform-csrf'] = options.csrf;
      if (options.json) headers['content-type'] = 'application/json';
      const body = options.method === 'POST'
        ? (options.json ? JSON.stringify(options.body) : new URLSearchParams(options.body)) : undefined;
      const response = await fetch(${JSON.stringify(path)}, { method: options.method, headers, body });
      return { status: response.status, url: new URL(response.url).pathname,
        text: await response.text(), cache: response.headers.get('cache-control') };
    })()`);
  }
}
const secretFrom = (response) => response.text.match(/<output>([0-9a-f]{64})<\/output>/)?.[1];
const first = await browser();
const second = await browser();
const password = 'Fictional browser passphrase';
const changed = 'Different fictional password';
async function formToken(page, path) {
  await page.visit(path);
  return page.evalPage('document.querySelector("[name=csrf]").value');
}
async function redeem(page, token, nextPassword) {
  return page.post('/ativar-conta', { csrf: await formToken(page, '/ativar-conta'), token, password: nextPassword });
}
async function login(page, login, password) {
  return page.post('/entrar', { login, password, csrf: await formToken(page, '/entrar') });
}
async function act(form) {
  return first.post('/administracao/usuarios', form);
}
async function idFor(login) {
  await first.visit('/administracao/usuarios');
  return first.evalPage(`[...document.querySelectorAll('details')].find(el => el.querySelector('summary').textContent.startsWith(${JSON.stringify(login + ' ·')})).querySelector('input[name=user]').value`);
}
try {
  assert.equal((await redeem(first, bootstrap, password)).url, '/entrar');
  assert.equal((await redeem(second, bootstrap, password)).status, 401);
  const unknown = await login(second, 'unknown.example', password);
  const wrong = await login(first, 'alpha.admin', changed);
  assert.equal(unknown.status, 401);
  assert.equal(wrong.status, 401);
  assert.match(unknown.text, /Não foi possível entrar/);
  assert.match(wrong.text, /Não foi possível entrar/);
  assert.equal((await login(first, 'alpha.admin', password)).url, '/');
  const original = (await first.cookies()).find(c => c.name === '__Host-platform');
  assert.equal(original.secure && original.httpOnly, true);
  assert.equal(original.sameSite, 'Lax');
  const rotated = await login(first, 'alpha.admin', password);
  assert.equal(rotated.url, '/');
  assert.notEqual((await first.cookies()).find(c => c.name === '__Host-platform').value, original.value);

  const invitation = secretFrom(await act({ action: 'create', login: 'beta.office' }));
  assert.ok(invitation);
  assert.equal((await redeem(second, invitation, password)).url, '/entrar');
  assert.equal((await login(second, 'beta.office', password)).url, '/');
  const beta = await idFor('beta.office');
  assert.equal((await second.get('/administracao/usuarios')).status, 403);
  assert.equal((await act({ action: 'grant_company', user: beta, company: 2, role: 'viewer' })).status, 200);
  const options = await second.get('/api/esocial/consulta/empresas');
  assert.equal(options.cache, 'no-store');
  assert.deepEqual(JSON.parse(options.text).map(company => company.id), [2]);
  const dashboard = await second.post('/api/platform-status', {});
  assert.equal(dashboard.status, 200);
  assert.equal(JSON.parse(dashboard.text).companies, 1);
  assert.equal((await second.call('/api/esocial/consulta/competencias', { company_id: 1 })).status, 403);
  assert.equal((await second.call('/api/esocial/consulta/competencias', { company_id: 2 })).status, 200);
  assert.equal((await second.call('/api/registry/companies', { id: 1, legal_name: 'Spoof' })).status, 403);
  assert.equal((await second.call('/api/esocial/consulta/exportar/xlsx', { company_id: 2 })).status, 403);
  assert.equal((await act({ action: 'grant_company', user: beta, company: 2, role: 'operator' })).status, 200);
  assert.equal((await second.call('/api/registry/companies', { id: 1, legal_name: 'Forged name' })).status, 403);
  assert.equal((await second.call('/api/esocial/consulta/exportar/xlsx',
    { company_id: 1, first: '2026-01', last: '2026-01' })).status, 403);
  const forged = 'aaaaaaaa-aaaa-4aaa-aaaa-aaaaaaaaaaaa';
  assert.equal((await second.get('/api/esocial/import-jobs/' + forged + '/publication')).status, 403);
  assert.equal((await second.call('/api/registry/previews/' + forged + '/confirm', { revision: 1 })).status, 403);
  assert.equal((await second.call('/api/esocial/consulta/competencias', { company_id: 2 }, 'bogus')).status, 403);

  await second.visit('/conta/sessoes');
  const betaSession = await second.evalPage('document.querySelector("button[name=session]").value');
  assert.equal((await act({ action: 'revoke', user: beta, session: betaSession })).status, 200);
  assert.equal((await second.get('/api/esocial/consulta/empresas')).status, 401);
  assert.equal((await login(second, 'beta.office', password)).url, '/');
  db("UPDATE auth.sessions s SET idle_until=clock_timestamp()-interval '1 second' FROM auth.users u WHERE s.user_id=u.id AND u.login='beta.office'");
  assert.equal((await second.get('/api/esocial/consulta/empresas')).status, 401);
  assert.equal((await login(second, 'beta.office', password)).url, '/');
  assert.equal((await second.post('/conta/senha', { current: password, password: changed })).url, '/conta/sessoes');
  assert.equal((await second.post('/sair', {})).url, '/entrar');
  assert.equal((await second.get('/api/esocial/consulta/empresas')).status, 401);
  const reset = secretFrom(await act({ action: 'reset', user: beta }));
  assert.ok(reset);
  assert.equal((await redeem(second, reset, password)).url, '/entrar');
  assert.equal((await redeem(second, reset, changed)).status, 401);
  assert.equal((await login(second, 'beta.office', password)).url, '/');
  assert.equal((await act({ action: 'disable', user: beta })).status, 200);
  assert.equal((await second.get('/api/esocial/consulta/empresas')).status, 401);
  assert.equal((await login(second, 'beta.office', password)).status, 401);

  const alpha = await idFor('alpha.admin');
  assert.equal((await act({ action: 'remove_global', user: alpha, role: 'administrator' })).status, 409);
  const token = await formToken(second, '/entrar');
  let limited = false;
  for (let attempt = 0; attempt < 20; attempt++) {
    const result = await second.post('/entrar', { csrf: token, login: 'rate.example', password });
    if (result.status === 429) { limited = true; break; }
    assert.equal(result.status, 401);
  }
  assert.equal(limited, true);
  const gammaCode = secretFrom(await act({ action: 'create', login: 'gamma.office' }));
  assert.ok(gammaCode);
  assert.equal((await redeem(second, gammaCode, password)).url, '/entrar');
  assert.equal((await login(second, 'gamma.office', password)).url, '/');
  const gamma = await idFor('gamma.office');
  assert.equal((await act({ action: 'grant_global', user: gamma, role: 'administrator' })).status, 200);
  for (const user of [alpha, gamma]) {
    assert.equal((await act({ action: 'grant_global', user, role: 'maintenance' })).status, 200);
    for (const company of [1, 2]) {
      assert.equal((await act({ action: 'grant_company', user, company, role: 'operator' })).status, 200);
    }
  }
  const batch = await first.call('/api/esocial/import-jobs/batches', { files: [{ name: 'fictional.xml', bytes: 32 }] });
  assert.equal(batch.status, 201);
  const draft = JSON.parse(batch.text).id;
  assert.equal((await second.call('/api/esocial/import-jobs/batches/' + draft + '/cancel', {})).status, 409);
  assert.equal((await first.call('/api/esocial/import-jobs/batches/' + draft + '/cancel', {})).status, 204);


  db(`CREATE FUNCTION audit.reject_fictional_test() RETURNS trigger LANGUAGE plpgsql AS $$
    BEGIN
      IF NEW.action='create' THEN RAISE EXCEPTION 'synthetic audit failure'; END IF;
      RETURN NEW;
    END $$;
    CREATE TRIGGER reject_audit BEFORE INSERT ON audit.events FOR EACH ROW EXECUTE FUNCTION audit.reject_fictional_test()`);
  assert.equal((await act({ action: 'create', login: 'rollback.example' })).status, 503);
  assert.equal(db("SELECT count(*) FROM auth.users WHERE login='rollback.example'"), '0');
  db('DROP TRIGGER reject_audit ON audit.events; DROP FUNCTION audit.reject_fictional_test()');

  const demotions = await Promise.all([
    act({ action: 'remove_global', user: gamma, role: 'administrator' }),
    second.post('/administracao/usuarios', { action: 'remove_global', user: alpha, role: 'administrator' }),
  ]);
  assert.deepEqual(demotions.map(result => result.status).sort(), [200, 403]);
  assert.equal(db("SELECT count(*) FROM auth.global_roles WHERE role='administrator'"), '1');

  console.log('HTTPS Chromium authentication, rotation, scope, CSRF, revocation, disabling, reset, throttle, session expiry, audit rollback and concurrent demotion passed in two browser contexts');
} finally {
  await first.close();
  await second.close();
  socket.close();
}
