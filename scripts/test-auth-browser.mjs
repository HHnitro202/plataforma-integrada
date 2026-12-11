// Requires a disposable identity_* database, Chromium's debugger and Node 20+.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { mkdir, writeFile, unlink } from 'node:fs/promises';
const origin = process.env.IDENTITY_TEST_ORIGIN;
const url = new URL(origin);
assert.equal(url.origin, origin);
assert.match(url.protocol, /^https?:$/);
assert.match(url.hostname, /^(?:localhost|127\.0\.0\.1|192\.168\.\d+\.\d+)$/);
const secure = url.protocol === 'https:';
const cookies = secure ?
  {session:'__Host-platform', csrf:'__Host-platform-csrf', entry:'__Host-platform-entry'} :
  {session:'platform-dev-session', csrf:'platform-dev-csrf', entry:'platform-dev-entry'};
const database = process.env.IDENTITY_TEST_DATABASE || 'identity_test';
const pgPort = process.env.IDENTITY_TEST_PG_PORT || '55489';
assert.match(database, /^identity_(?:test|http|https|proxy|admin_panel_test|console_test|console_tls_test|console_navigation_test|console_account_test|console_password_test|console_shutdown_test|console_upgrade_test)$/);
assert.match(pgPort, /^\d{1,5}$/);
const debuggerUrl = process.env.IDENTITY_TEST_CDP;
const bootstrap = process.env.IDENTITY_TEST_ENROLLMENT;
const socketDir = process.env.IDENTITY_TEST_PG_SOCKET;
assert.match(socketDir, /\/multi-user-tools\/socket$/);
function db(sql) {
  return execFileSync('psql', ['-h', socketDir, '-p', pgPort, '-U', 'platform_owner', '-d', database,
    '-Atq', '-v', 'ON_ERROR_STOP=1', '-c', sql], { encoding: 'utf8' }).trim();
}
assert.match(debuggerUrl, /^http:\/\/127\.0\.0\.1:[0-9]+$/);
if (process.env.IDENTITY_TEST_EXISTING_ADMIN !== '1') assert.match(bootstrap, /^[0-9a-f]{64}$/);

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
    async screenshot(path, width, height) {
      await rpc('Emulation.setDeviceMetricsOverride', {width, height, deviceScaleFactor: 1, mobile: false}, sessionId);
      const image = await rpc('Page.captureScreenshot', {format: 'png'}, sessionId);
      await writeFile(path, Buffer.from(image.data, 'base64'), {mode: 0o600});
    },
    async viewport(width, height) {
      await rpc('Emulation.setDeviceMetricsOverride', {width, height, deviceScaleFactor: 1, mobile: false}, sessionId);
    },
    async press(key) {
      const code = { Enter: 13, Escape: 27 }[key];
      await rpc('Page.bringToFront', {}, sessionId);
      const event = { key, code: key, windowsVirtualKeyCode: code };
      const text = key === 'Enter' ? '\r' : undefined;
      await rpc('Input.dispatchKeyEvent', { ...event, type: text ? 'keyDown' : 'rawKeyDown', text }, sessionId);
      await rpc('Input.dispatchKeyEvent', { ...event, type: 'keyUp' }, sessionId);
    },
    post: (path, form) => request(path, { method: 'POST', body: form }),
    async cookies() { return (await rpc('Network.getCookies', { urls: [origin] }, sessionId)).cookies; },
    async clear(name) { await rpc('Network.deleteCookies', { name, url: origin }, sessionId); },
    async call(path, body, csrf) {
      return request(path, { method: 'POST', body, json: true, csrf });
    },
    download: (path, body) => request(path, { method: 'POST', body, json: true, binary: true }),
    async get(path) { return request(path, { method: 'GET' }); },
    close: () => rpc('Target.disposeBrowserContext', { browserContextId }),
  };
  async function request(path, options) {
    return evalPage(`(async () => {
      const options = ${JSON.stringify(options)};
      const headers = { 'x-esocial-request': '1' };
      const csrf = document.cookie.split(';').map(c => c.trim()).find(c => c.startsWith(${JSON.stringify(cookies.csrf + '=')}))?.split('=')[1];
      if (options.csrf !== undefined || csrf) headers['x-platform-csrf'] = options.csrf ?? csrf;
      if (options.method === 'POST' && !options.json && options.body && !('csrf' in options.body)) options.body.csrf = csrf;
      if (options.json) headers['content-type'] = 'application/json';
      const body = options.method === 'POST'
        ? (options.json ? JSON.stringify(options.body) : new URLSearchParams(options.body)) : undefined;
      const response = await fetch(${JSON.stringify(path)}, { method: options.method, headers, body });
      if (options.binary) return {status:response.status, bytes:[...new Uint8Array(await response.arrayBuffer())]};
      return { status: response.status, url: new URL(response.url).pathname,
        text: await response.text(), cache: response.headers.get('cache-control') };
    })()`);
  }
}
const secretFrom = (response) => response.text.match(/<output>([0-9a-f]{64})<\/output>/)?.[1];
const first = await browser();
const second = await browser();
const password = 'Fictional browser passphrase';
const changed = 'F1ct!0n8';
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
const stageOneResolutions = [[1920, 1080], [1366, 768], [390, 844]];
async function captureStageOne(page, name, path) {
  const captures = process.env.IDENTITY_TEST_STAGE1_SCREENSHOTS;
  if (!captures) return;
  await mkdir(captures, { recursive: true, mode: 0o700 });
  for (const [width, height] of stageOneResolutions) {
    await page.viewport(width, height);
    await page.visit(path);
    assert.equal(await page.evalPage('location.pathname'), path);
    const loaded = {
      empresas: "document.querySelectorAll('.registry-choice').length > 0",
      'horas-extras': "document.querySelector('.working-company summary') !== null",
    }[name];
    if (loaded) {
      let ready = false;
      for (let attempt = 0; attempt < 70 && !ready; attempt++) {
        ready = await page.evalPage(loaded);
        if (!ready) await new Promise(resolve => setTimeout(resolve, 100));
      }
      assert.equal(ready, true, name + ': dados disponíveis para captura');
    }
    const layout = await page.evalPage(`({
      client: document.documentElement.clientWidth,
      scroll: document.documentElement.scrollWidth,
      heading: document.querySelectorAll('h1').length,
      main: document.querySelectorAll('main').length
    })`);
    assert.ok(layout.scroll <= layout.client + 1, name + ' ' + width + ': ' + JSON.stringify(layout));
    assert.equal(layout.heading, 1, name);
    assert.equal(layout.main, 1, name);
    await page.screenshot(captures + '/' + name + '-' + width + 'x' + height + '.png', width, height);
  }
  await page.viewport(1366, 768);
}

try {
  if (process.env.FIX002_E31) {
    const { payrollReview } = await import('./test-fix002-e31.mjs');
    const web = Number(process.env.IDENTITY_TEST_SIGNAL_PID);
    const binary = process.env.IDENTITY_TEST_WEB_BINARY;
    assert.ok(Number.isInteger(web) && web > 1 && binary);
    assert.match(socketDir, /^\/tmp\//);
    let restarted;
    const live = () => {
      try { execFileSync('curl', ['-kfsS', '--max-time', '1', origin + '/health/live'], {stdio:'ignore'}); return true; }
      catch { return false; }
    };
    const waitLive = async (active) => {
      for (let attempt=0; attempt<100; attempt++) {
        if (live()===active) return;
        await new Promise(resolve=>setTimeout(resolve,80));
      }
      throw new Error('O servidor descartável não atingiu o estado esperado.');
    };
    try {
      await payrollReview({
        first, second, db, enrollment:bootstrap, login, redeem, secretFrom, directory:process.env.FIX002_E31,
        async restart() {
          process.kill(web,'SIGTERM');
          await waitLive(false);
          restarted=spawn(binary,[],{stdio:'ignore'});
          await waitLive(true);
        }
      });
    } finally {
      if (restarted && restarted.exitCode===null && restarted.signalCode===null) {
        const exited=new Promise(resolve=>restarted.once('exit',resolve));
        restarted.kill('SIGTERM');
        await exited;
      }
    }
    await first.close();
    await second.close();
    socket.close();
    process.exit(0);
  }
  if (process.env.FIX002_CONSULTATION) {
    assert.match(socketDir, /^\/tmp\//);
    const { consultation } = await import('./test-fix002-consultation.mjs');
    await consultation({mode:process.env.FIX002_CONSULTATION,dir:process.env.FIX002_EVIDENCE,
      first,second,db,enrollment:bootstrap,login,redeem,secretFrom,transaction});
    await first.close();
    await second.close();
    socket.close();
    process.exit(0);
  }
  if (process.env.IDENTITY_TEST_STAGE2 === '1') {
    const { stage2 } = await import('./test-stage2-onboarding.mjs');
    const observe = await browser();
    const web = Number(process.env.IDENTITY_TEST_SIGNAL_PID);
    const binary = process.env.IDENTITY_TEST_WEB_BINARY;
    assert.ok(Number.isInteger(web) && web > 1 && binary);
    assert.match(socketDir, /^\/tmp\//);
    let restarted;
    const probe = () => {
      try { execFileSync('curl', ['-kfsS', '--max-time', '1', origin + '/health/live'], {stdio:'ignore'}); return true; }
      catch { return false; }
    };
    const waitFor = async (active) => {
      for (let attempt=0; attempt<100; attempt++) {
        if (probe() === active) return;
        await new Promise(resolve => setTimeout(resolve, 80));
      }
      throw new Error('Test web process did not reach expected readiness');
    };
    try {
      await stage2({admin:first, employee:second, observe, db, enrollment:bootstrap, async visitAgain() {
        process.kill(web, 'SIGTERM');
        await waitFor(false);
        restarted = spawn(binary, [], {stdio:'ignore'});
        await waitFor(true);
      }});
    } finally {
      if (restarted && restarted.exitCode === null && restarted.signalCode === null) {
        const exited = new Promise(resolve => restarted.once('exit', resolve));
        restarted.kill('SIGTERM');
        await exited;
      }
      await observe.close();
    }
    await first.close();
    await second.close();
    socket.close();
    process.exit(0);
  }
  if (process.env.IDENTITY_TEST_EXISTING_ADMIN === '1') {
    assert.equal((await login(first, 'alpha.admin', password)).url, '/');
    await first.visit('/');
    assert.equal(await first.evalPage(`document.querySelectorAll('.main-sidebar a[href="/administracao"]').length`), 1);
    const consolePage = await first.get('/administracao');
    assert.equal(consolePage.status, 200);
    assert.match(consolePage.text, /Contas cadastradas/);
    assert.equal((await first.get('/administracao/usuarios')).status, 200);
    await second.visit('/entrar');
    assert.equal((await second.get('/administracao')).url, '/entrar');
    console.log('Existing administrator signed in with the original password after migration 0017');
    await first.close();
    await second.close();
    socket.close();
    process.exit(0);
  }
  await second.visit('/');
  assert.equal(await second.evalPage('location.pathname'), '/entrar');
  assert.equal((await second.get('/administracao')).url, '/entrar');
  assert.equal(await second.evalPage(`document.querySelectorAll('a[href="/administracao"]').length`), 0);
  assert.equal(await second.evalPage("document.querySelectorAll('.main-sidebar, .platform-account').length"), 0);
  assert.ok(await second.evalPage(`document.querySelector('a[href="/ajuda#primeiro-acesso"]') !== null`));
  await captureStageOne(second, 'entrada', '/entrar');
  await captureStageOne(second, 'ativacao', '/ativar-conta');
  assert.equal((await redeem(first, bootstrap, password)).url, '/entrar');
  const usedCode = await redeem(second, bootstrap, password);
  assert.equal(usedCode.status, 401);
  assert.match(usedCode.text, /Não foi possível usar este código/);
  assert.match(usedCode.text, /<form method="post" action="\/ativar-conta"/);
  const unknown = await login(second, 'unknown.example', password);
  const wrong = await login(first, 'alpha.admin', changed);
  assert.equal(unknown.status, 401);
  assert.equal(wrong.status, 401);
  assert.match(unknown.text, /Não foi possível entrar/);
  assert.match(wrong.text, /Não foi possível entrar/);
  await first.visit('/entrar');
  await first.evalPage(`(() => {
    const form = document.querySelector('form[action="/entrar"]');
    form.elements.login.value = 'alpha.admin';
    form.elements.password.value = ${JSON.stringify(password)};
    form.requestSubmit();
  })()`);
  let signedIn = false;
  for (let attempt = 0; attempt < 75 && !signedIn; attempt++) {
    try {
      signedIn = await first.evalPage('location.pathname === "/" && document.readyState === "complete"');
    } catch {}
    if (!signedIn) await new Promise(resolve => setTimeout(resolve, 40));
  }
  assert.equal(signedIn, true, 'Native login form should preserve the same-origin POST');
  const original = (await first.cookies()).find(c => c.name === cookies.session);
  assert.equal(original.secure, secure);
  assert.equal(original.httpOnly, true);
  const csrfCookie = (await first.cookies()).find(c => c.name === cookies.csrf);
  const entryCookie = (await first.cookies()).find(c => c.name === cookies.entry);
  assert.equal(csrfCookie.secure, secure);
  assert.equal(csrfCookie.sameSite, 'Strict');
  assert.equal(entryCookie.secure, secure);
  assert.equal(entryCookie.httpOnly, true);
  assert.equal(original.sameSite, 'Lax');
  const rotated = await login(first, 'alpha.admin', password);
  assert.equal(rotated.url, '/');
  assert.notEqual((await first.cookies()).find(c => c.name === cookies.session).value, original.value);

  if (process.env.IDENTITY_TEST_RELOAD === '1') {
    await first.visit('/');
    await first.evalPage('window.beforeTransportTestReload = true');
    const fixture = 'public/identity-reload-' + process.pid + '.txt';
    try {
      await new Promise(resolve => setTimeout(resolve, 1000));
      await writeFile(fixture, 'Fictional authenticated reload check');
      let reloaded = false;
      for (let attempt = 0; attempt < 40; attempt++) {
        await new Promise(resolve => setTimeout(resolve, 200));
        try {
          reloaded = await first.evalPage("location.pathname === '/' && document.readyState === 'complete' && !window.beforeTransportTestReload");
          if (reloaded) break;
        } catch {}
      }
      assert.equal(reloaded, true);
      console.log('Authenticated hot reload passed at ' + origin);
    } finally { await unlink(fixture).catch(() => {}); }
  }

  assert.equal(db("SELECT count(*) FROM auth.company_roles r JOIN auth.users u ON u.id=r.user_id WHERE u.login='alpha.admin'"), '0');
  assert.equal((await first.get('/api/esocial/consulta/empresas')).status, 200);
  assert.equal((await first.call('/api/esocial/consulta/exportar/xlsx',
    { company_id: 1, first: '2026-01', last: '2026-01', reference_profile: true })).status, 200);
  assert.equal((await first.get('/administracao/')).url, '/administracao');
  assert.equal((await first.get('/esocial/importar')).status, 200);

  const consoleLink = '.main-sidebar a[href="/administracao"]';
  const linkScript = 'document.querySelectorAll(' + JSON.stringify(consoleLink) + ')';
  await first.visit('/');
  assert.equal(await first.evalPage(linkScript + '.length'), 1);
  assert.equal(await first.evalPage(`document.querySelectorAll('a[href="/administracao"]').length`), 1);
  assert.equal(await first.evalPage(`document.querySelector('.account-trigger strong').textContent`), 'alpha.admin');
  assert.equal(await first.evalPage(`document.querySelector('.platform-account a[href="/conta/sessoes"]').textContent.trim()`), 'Minhas sessões');
  await first.evalPage(linkScript + '[0].click()');
  for (let attempt = 0; attempt < 50; attempt++) {
    if (await first.evalPage('location.pathname') === '/administracao') break;
    await new Promise(resolve => setTimeout(resolve, 40));
  }
  assert.equal(await first.evalPage('location.pathname'), '/administracao');
  const overview = await first.get('/administracao');
  assert.equal(overview.status, 200);
  assert.match(overview.text, /Sessões ociosas/);
  assert.match(overview.text, /Entradas nos últimos 7 dias/);
  const security = await first.get('/administracao/auditoria?security=true&days=1');
  assert.equal(security.status, 200);
  assert.match(security.text, /Credenciais recusadas/);
  assert.equal(db("SELECT count(*) FROM audit.events e JOIN auth.users u ON u.id=e.subject_id WHERE e.action='login' AND e.outcome='failure' AND u.login='alpha.admin' AND e.source_ip IS NOT NULL"), '1');

  assert.equal((await act({ action: 'create', login: 'incomplete.office', initial_role: 'viewer' })).status, 400);
  assert.equal(db("SELECT count(*) FROM auth.users WHERE login='incomplete.office'"), '0');
  const invitation = secretFrom(await act({ action: 'create', login: 'beta.office' }));
  assert.equal((await first.post('/administracao/empresas', {users:'beta.office', company:2, role:'viewer', operation:'grant'})).status, 200);
  assert.equal(db("SELECT scope_kind||':'||cardinality(company_scope)||':'||(company_id IS NULL) FROM audit.events WHERE action='create' AND target=(SELECT id::text FROM auth.users WHERE login='beta.office')"), 'platform:0:true');
  assert.ok(invitation);
  assert.equal((await redeem(second, invitation, password)).url, '/entrar');
  assert.equal((await login(second, 'beta.office', password)).url, '/');
  const beta = await idFor('beta.office');
  await second.visit('/');
  assert.equal(await second.evalPage(`document.querySelectorAll('a[href="/administracao"]').length`), 0);
  assert.equal(await second.evalPage(`document.querySelector('.account-trigger strong').textContent`), 'beta.office');
  const deniedConsole = await second.get('/administracao');
  assert.match(deniedConsole.text, /Acesso negado/);
  assert.match(deniedConsole.text, /id="platform-navigation"/);
  assert.equal((await second.get('/administracao')).status, 403);
  assert.equal(JSON.parse((await second.post('/api/platform-status', {})).text).can_open_admin_console, false);
  assert.equal((await second.get('/administracao/usuarios')).status, 403);
  assert.equal((await second.get('/administracao/sessoes')).status, 403);
  assert.equal((await second.get('/administracao/auditoria')).status, 403);
  assert.equal((await act({ action: 'grant_company', user: beta, company: 99999, role: 'viewer' })).status, 403);
  assert.equal(db("SELECT scope_kind||':'||company_id||':'||company_scope::text FROM audit.events WHERE action='grant_company' AND target=(SELECT id::text FROM auth.users WHERE login='beta.office')"), 'companies:2:{2}');
  const adminViews = [
    ['', 'Painel administrativo'],
    ['/usuarios', 'Administração de usuários'],
    ['/funcoes?user=' + beta, 'Permissões efetivas de beta.office'],
    ['/empresas?company=2', 'Acesso às empresas'],
    ['/sessoes', 'Sessões da plataforma'],
    ['/processamentos', 'Processamentos'],
    ['/auditoria', 'Auditoria da plataforma'],
    ['/seguranca', 'Segurança'],
    ['/saude', 'Saúde do sistema'],
    ['/configuracoes', 'Configurações'],
    ['/diagnostico', 'Diagnóstico'],
    ['/ajuda', 'Ajuda administrativa'],
  ];
  if (process.env.IDENTITY_TEST_ADMIN_CONSOLE === '1') {
    db("DELETE FROM auth.role_permissions WHERE role='administrator' AND permission='audit.read'");
    try {
      const partialOverview = await first.get('/administracao');
      assert.equal(partialOverview.status, 200);
      assert.match(partialOverview.text, /Contas cadastradas/);
      assert.doesNotMatch(partialOverview.text, /href="\/administracao\/auditoria"/);
      assert.equal((await first.get('/administracao/auditoria')).status, 403);
      assert.equal(JSON.parse((await first.post('/api/admin-console-access', {})).text), true);
      const partialUsers = await first.get('/administracao/usuarios');
      assert.doesNotMatch(partialUsers.text, /href="\/administracao\/auditoria"/);
    } finally {
      db("INSERT INTO auth.role_permissions(role,permission) VALUES('administrator','audit.read')");
    }
    for (const [path, heading] of adminViews) {
      const authorized = await first.get('/administracao' + path);
      assert.equal(authorized.status, 200, path + ': ' + authorized.text.slice(0,180));
      assert.ok(authorized.text.includes(heading), path + ': ' + heading);
      assert.match(authorized.text, /id="platform-navigation"/);
      assert.equal((authorized.text.match(/class="layout"/g) || []).length, 1);
      assert.equal((authorized.text.match(/aria-label="Conta"/g) || []).length, 1);
      assert.equal(authorized.cache, 'no-store');
      assert.equal((await second.get('/administracao' + path)).status, 403);
    }
    assert.equal((await first.get('/administracao/usuarios?q=unknown.example')).text.includes('Nenhuma conta encontrada'), true);
    db('REVOKE SELECT ON jobs.queue FROM platform_app');
    try {
      const partial = await first.get('/administracao');
      assert.equal(partial.status, 200);
      assert.match(partial.text, /histórico de processamentos está temporariamente indisponível/);
    } finally {
      db('GRANT SELECT ON jobs.queue TO platform_app');
    }
    const health = await first.get('/administracao/saude');
    assert.doesNotMatch(health.text, /postgresql:\/\/|DATABASE_URL|ESOCIAL_STORAGE_DIR/);
    assert.match(health.text, /Processador eSocial<\/th><td>Indisponível/);
    if (process.env.IDENTITY_TEST_DEGRADED_STORAGE === '1') {
      assert.match(health.text, /Armazenamento gerenciado<\/th><td>Indisponível/);
    } else {
      assert.match(health.text, /Armazenamento gerenciado<\/th><td>Disponível/);
    }
    assert.equal((await first.post('/administracao/empresas', {
      users:'beta.office\nmissing.office', company:1, role:'viewer', operation:'grant',
    })).status, 400);
    const count = () => db("SELECT count(*) FROM auth.company_roles r JOIN auth.users u ON u.id=r.user_id WHERE r.company_id=1 AND r.role='viewer' AND u.login='beta.office'");
    assert.equal(count(), '0');
    const grant = {users:'beta.office', company:1, role:'viewer', operation:'grant'};
    const revoke = {...grant, operation:'remove'};
    assert.equal((await second.post('/administracao/empresas', grant)).status, 403);
    const duplicates = await Promise.all([
      first.post('/administracao/empresas', grant), first.post('/administracao/empresas', grant),
    ]);
    for (const result of duplicates) assert.equal(result.url, '/administracao/empresas');
    assert.equal(count(), '1');
    assert.equal(db("SELECT count(*) FROM audit.events WHERE company_id=1 AND action='grant_company'"), '1');
    assert.equal((await first.post('/administracao/empresas', revoke)).url, '/administracao/empresas');
    assert.equal(count(), '0');
    assert.equal(db("SELECT count(*) FROM audit.events WHERE company_id=1 AND action='remove_company'"), '1');
    const audit = await first.get('/administracao/auditoria?action=remove_company&company=1');
    assert.match(audit.text, /remove_company/);
    const entry = db("SELECT id FROM audit.events WHERE company_id=1 AND action='remove_company'");
    assert.match((await first.get('/administracao/auditoria?event=' + entry)).text, /Evento de auditoria/);
    assert.equal((await second.get('/administracao/auditoria?event=' + entry)).status, 403);
    db("INSERT INTO jobs.queue(kind) VALUES ('system.probe')");
    assert.match((await first.get('/administracao/processamentos?module=platform')).text, /Verificação da fila/);
    const masked = db("INSERT INTO audit.events(actor_kind,action,resource,outcome,request_id,scope_kind) VALUES ('console','fictional_unknown_scope','access','failure',gen_random_uuid(),'unknown') RETURNING id");
    assert.equal((await first.get('/administracao/auditoria?event=' + masked)).status, 403);
    const crossScope = db("INSERT INTO audit.events(actor_kind,action,resource,outcome,request_id,scope_kind,company_scope) VALUES ('console','fictional_two_companies','access','success',gen_random_uuid(),'companies',ARRAY[1,2]) RETURNING id");
    assert.equal((await first.get('/administracao/auditoria?event=' + crossScope)).status, 200);
    db("DELETE FROM auth.role_permissions WHERE role='administrator' AND permission='companies.access'");
    try {
      assert.equal((await first.get('/administracao/empresas?company=2')).status, 403);
      assert.equal((await first.get('/administracao/auditoria?event=' + crossScope)).status, 403);
      assert.equal((await first.post('/administracao/empresas', grant)).status, 403);
    } finally {
      db("INSERT INTO auth.role_permissions(role,permission) VALUES('administrator','companies.access')");
    }
    const captures = process.env.IDENTITY_TEST_SCREENSHOTS;
    if (captures) {
      await mkdir(captures, {recursive:true, mode:0o700});
      for (const [path] of adminViews) {
        const full='/administracao' + path;
        await first.visit(full);
        assert.equal(await first.evalPage('location.pathname'), full.split('?')[0]);
        const name=path.split('?')[0].slice(1) || 'visao-geral';
        await first.screenshot(captures + '/' + name + '.png', 1440, 1000);
      }
      await first.viewport(390, 844);
      for (const [path] of adminViews) {
        await first.visit('/administracao' + path);
        const viewport = await first.evalPage('({width:document.documentElement.clientWidth, content:document.documentElement.scrollWidth})');
        assert.ok(viewport.content <= viewport.width + 1, path + ': ' + JSON.stringify(viewport));
      }
      await first.visit('/administracao');
      await first.screenshot(captures + '/visao-geral-mobile.png', 390, 844);
      await first.viewport(1440, 1000);
    }
    await first.visit('/');
    console.log('Administration console authorization, bulk assignments, audit, and scoped queue passed');
    if (process.env.IDENTITY_TEST_DEGRADED_STORAGE === '1') {
      console.log('Authenticated console remains available with failed storage at ' + origin);
      await first.close();
      await second.close();
      socket.close();
      process.exit(0);
    }
  }
  await first.viewport(390, 844);
  await first.visit('/');
  await first.evalPage("document.querySelector('.shell-menu-button').focus()");
  await first.press('Enter');
  assert.equal(await first.evalPage("document.querySelector('#platform-navigation').matches(':popover-open')"), true);
  await first.press('Escape');
  assert.equal(await first.evalPage("document.querySelector('#platform-navigation').matches(':popover-open')"), false);
  await first.evalPage("document.querySelector('.account-trigger').focus()");
  await first.press('Enter');
  assert.equal(await first.evalPage("document.querySelector('#platform-account').matches(':popover-open')"), true);
  await first.evalPage("document.querySelector('#platform-account a[href=\"/conta/sessoes\"]').click()");
  for (let attempt = 0; attempt < 50; attempt++) {
    if (await first.evalPage("location.pathname") === '/conta/sessoes') break;
    await new Promise(resolve => setTimeout(resolve, 40));
  }
  assert.equal(await first.evalPage("document.querySelector('h1').textContent"), 'Sessões ativas');
  assert.equal(await first.evalPage("document.querySelectorAll('.layout').length"), 1);
  await first.viewport(1366, 768);
  await captureStageOne(first, 'administracao', '/administracao');
  await captureStageOne(first, 'usuarios', '/administracao/usuarios');
  await captureStageOne(first, 'conta', '/conta/sessoes');
  await captureStageOne(first, 'senha', '/conta/senha');
  const assignedAdmin = await idFor('alpha.admin');
  for (const company of [1, 2]) {
    assert.equal((await act({ action: 'grant_company', user: assignedAdmin, company, role: 'operator' })).status, 200);
  }
  assert.equal((await first.get('/administracao')).status, 200);
  assert.deepEqual(JSON.parse((await first.get('/api/esocial/consulta/empresas')).text)
    .map(company => company.id).sort(), [1, 2]);
  assert.equal((await first.call('/api/esocial/consulta/exportar/xlsx',
    { company_id: 1, first: '2026-01', last: '2026-01', reference_profile: true })).status, 200);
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
  assert.equal((await second.get('/administracao')).status, 403);
  assert.equal((await second.call('/api/registry/companies', { id: 1, legal_name: 'Forged name' })).status, 403);
  db("INSERT INTO core.company_identifiers VALUES ('1','12340000',1); INSERT INTO core.establishments(company_id,kind,number) VALUES (1,'1','12340000000190')");
  const restrictedCompany = '/api/registry/companies';
  const employerConflict = await second.call(restrictedCompany, {
    id: 2, legal_name: 'Empresa fictícia B', employer: {kind:'1',number:'12340000'},
  });
  const establishmentConflict = await second.call(restrictedCompany, {
    id: 2, legal_name: 'Empresa fictícia B', establishment: {
      label: 'Unidade fictícia', registration: {kind:'1',number:'12340000000190'},
    },
  });
  assert.equal(employerConflict.status, 409);
  assert.equal(establishmentConflict.status, 409);
  assert.equal(employerConflict.text, establishmentConflict.text);
  assert.match(establishmentConflict.text, /administrador de cadastros/);
  db("INSERT INTO core.company_identifiers VALUES ('1','12340001',2); INSERT INTO core.people(cpf) VALUES ('00100000000'),('00200000000'); INSERT INTO esocial.employment_relationships(company_id,person_id) SELECT CASE WHEN cpf='00100000000' THEN 2 ELSE 1 END,id FROM core.people");
  const relation = Number(db("SELECT id FROM esocial.employment_relationships WHERE company_id=2"));
  const reassign = (cpf) => second.call('/api/registry/workers', {
    relationship_id:relation, company_id:2, input:{
      fields:{cpf,employer_kind:'1',employer_number:'12340001'}, status:null, replace_confirmed:false,
    },
  });
  const inaccessibleCpf = await reassign('00200000000');
  const absentCpf = await reassign('00300000000');
  assert.equal(inaccessibleCpf.status, 409);
  assert.equal(inaccessibleCpf.text, establishmentConflict.text);
  assert.equal(absentCpf.text, establishmentConflict.text);
  assert.equal((await second.call('/api/esocial/consulta/exportar/xlsx',
    { company_id: 1, first: '2026-01', last: '2026-01' })).status, 403);
  await captureStageOne(first, 'visao-geral', '/');
  await captureStageOne(first, 'empresas', '/empresas');
  await captureStageOne(first, 'horas-extras', '/esocial/horas-extras/consulta');
  if (process.env.IDENTITY_TEST_UI === '1') {
    await second.visit('/empresas');
    const companyName = db('SELECT legal_name FROM core.companies WHERE id=2');
    assert.ok(companyName);
    const ready = await second.evalPage(`new Promise(resolve => {
      const company = ${JSON.stringify(companyName)};
      let attempt = 0;
      const timer = setInterval(() => {
        const choice = [...document.querySelectorAll('.registry-choice')]
          .find(el => el.textContent.startsWith(company));
        const input = document.querySelector('input[name=legal_name]');
        if (input?.value === company) {
          clearInterval(timer);
          resolve(true);
        } else if (++attempt >= 50) {
          clearInterval(timer);
          resolve(false);
        } else if (choice) {
          choice.click();
        }
      }, 100);
    })`);
    assert.equal(ready, true);
    await second.evalPage("const input = document.querySelector('input[name=legal_name]'); input.value = 'Fictional browser transport check'; input.form.requestSubmit()");
    for (let attempt = 0; attempt < 30 && db('SELECT legal_name FROM core.companies WHERE id=2') !== 'Fictional browser transport check'; attempt++) {
      await new Promise(resolve => setTimeout(resolve, 150));
    }
    assert.equal(db('SELECT legal_name FROM core.companies WHERE id=2'), 'Fictional browser transport check');
    console.log('Hydrated company form submitted independent CSRF proof at ' + origin);
  }
  const forged = 'aaaaaaaa-aaaa-4aaa-aaaa-aaaaaaaaaaaa';
  assert.equal((await second.get('/api/esocial/import-jobs/' + forged + '/publication')).status, 403);
  assert.equal((await second.call('/api/registry/previews/' + forged + '/confirm', { revision: 1 })).status, 403);
  assert.equal((await second.call('/api/esocial/consulta/competencias', { company_id: 2 }, 'bogus')).status, 403);

  await second.visit('/conta/sessoes');
  const betaSession = await second.evalPage('document.querySelector("button[name=session]").value');
  db("UPDATE auth.sessions SET seen_at=clock_timestamp()-interval '7 minutes' WHERE id=" + "'" + betaSession + "'");
  const sessions = await first.get('/administracao/sessoes');
  assert.equal(sessions.status, 200);
  assert.match(sessions.text, /beta\.office/);
  assert.match(sessions.text, /Ociosa/);
  assert.ok(Number(db("SELECT count(*) FROM auth.sessions WHERE id='" + betaSession + "' AND last_ip IS NOT NULL")) > 0);
  assert.equal((await first.post('/administracao/sessoes', { action: 'revoke', user: beta, session: betaSession })).url, '/administracao/sessoes');
  assert.equal((await second.get('/api/esocial/consulta/empresas')).status, 401);
  assert.equal((await login(second, 'beta.office', password)).url, '/');
  db("UPDATE auth.sessions s SET idle_until=clock_timestamp()-interval '1 second' FROM auth.users u WHERE s.user_id=u.id AND u.login='beta.office'");
  assert.equal((await second.get('/api/esocial/consulta/empresas')).status, 401);
  assert.equal((await login(second, 'beta.office', password)).url, '/');
  await second.visit('/conta/senha');
  assert.equal(await second.evalPage('document.querySelector("input[name=password]").minLength'), 8);
  assert.equal((await second.post('/conta/senha', { current: password, password: changed.slice(0, 7) })).status, 400);
  assert.equal((await second.post('/conta/senha', { current: password, password: changed })).url, '/conta/sessoes');
  await second.visit('/conta/sessoes');
  const previousSession = (await second.cookies()).find(cookie => cookie.name === cookies.session);
  assert.ok(previousSession);
  await second.evalPage(`(() => {
    document.querySelector('.account-trigger').click();
    document.querySelector('#platform-account form[action="/sair"] button').click();
  })()`);
  for (let attempt = 0; attempt < 50; attempt++) {
    if (await second.evalPage('location.pathname') === '/entrar') break;
    await new Promise(resolve => setTimeout(resolve, 40));
  }
  assert.equal(await second.evalPage('location.pathname'), '/entrar');
  assert.equal((await second.cookies()).some(cookie => cookie.name === cookies.session), false);
  assert.equal((await second.get('/api/esocial/consulta/empresas')).status, 401);
  const reset = secretFrom(await act({ action: 'reset', user: beta }));
  assert.ok(reset);
  await second.visit('/ativar-conta');
  assert.equal(await second.evalPage('document.querySelector("input[name=password]").minLength'), 8);
  assert.equal((await redeem(second, reset, changed.slice(0, 7))).status, 400);
  assert.equal((await redeem(second, reset, changed)).url, '/entrar');
  assert.equal((await redeem(second, reset, password)).status, 401);
  assert.equal((await login(second, 'beta.office', changed)).url, '/');
  assert.equal((await act({ action: 'disable', user: beta })).status, 200);
  assert.equal((await second.get('/api/esocial/consulta/empresas')).status, 401);
  assert.equal((await login(second, 'beta.office', changed)).status, 401);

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
  assert.match((await first.get('/administracao/auditoria?security=true&days=1')).text, /Limite de tentativas de entrada atingido/);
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
  if (process.env.IDENTITY_TEST_ADMIN_CONSOLE === '1') {
    const history = await first.get('/api/esocial/import-jobs');
    assert.equal(history.status, 200);
    assert.equal(JSON.parse(history.text).issue, 'processor_unavailable');
    assert.equal(JSON.parse(history.text).enabled, true);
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

  const catalog = await first.call('/api/esocial/rubricas/catalogos', { name: 'Fictional audit catalog', source: 'Fixture' });
  assert.equal(catalog.status, 200);
  async function rubricDraft(code) {
    return first.evalPage(`(async () => {
      const template = await (await fetch('/esocial/rubricas/modelo.csv')).text();
      const form = new FormData();
      form.append('arquivo', new Blob([template, ${JSON.stringify(code)} + ';;Rubrica fictícia;;;2026-01;;;;' + String.fromCharCode(13,10)]), 'fixture.csv');
      const csrf = document.querySelector('input[name=csrf]').value;
      const res = await fetch('/api/esocial/rubricas/catalogos/' + ${JSON.stringify(catalog.text)} + '/importar',
        {method:'POST', headers:{'x-esocial-request':'1','x-platform-csrf':csrf},body:form});
      if (!res.ok) throw new Error('could not create fixture draft');
      return res.json();
    })()`);
  }
  await first.visit('/administracao/usuarios');
  const confirm = await rubricDraft('FIXTURE1');
  const confirmation = { revision: confirm.revision, rows: confirm.rows, confirm: true };
  const reviewPath = '/api/esocial/rubricas/revisoes/' + confirm.id;
  const confirmations = await Promise.all([first.call(reviewPath, confirmation), first.call(reviewPath, confirmation)]);
  assert.deepEqual(confirmations.map(res => res.status), [200, 200]);
  assert.equal(confirmations[0].text, confirmations[1].text);
  assert.equal((await first.call(reviewPath, confirmation)).status, 200);
  assert.equal(db("SELECT count(*) FROM audit.events WHERE action='confirm_rubrics'"), '1');
  assert.equal(db("SELECT count(*) FROM core.rubric_definitions WHERE code='FIXTURE1'"), '1');

  const cancel = await rubricDraft('FIXTURE2');
  const cancelPath = '/api/esocial/rubricas/revisoes/' + cancel.id;
  const deadline = await Promise.all([
    first.call(cancelPath, { revision: cancel.revision, rows: cancel.rows, confirm: true }),
    first.evalPage(`fetch(${JSON.stringify(cancelPath)}, {method:'DELETE', headers:{'x-esocial-request':'1',
      'x-platform-csrf':document.querySelector('input[name=csrf]').value}}).then(r=>r.status)`),
  ]);
  assert.ok((deadline[0].status === 200 && deadline[1] === 403)
    || (deadline[0].status === 409 && deadline[1] === 204));
  assert.equal(db("SELECT count(*) FROM core.rubric_definitions WHERE code='FIXTURE2'"),
    deadline[0].status === 200 ? '1' : '0');
  assert.equal(db("SELECT count(*) FROM audit.events WHERE action='confirm_rubrics'"),
    deadline[0].status === 200 ? '2' : '1');

  db("INSERT INTO audit.events(actor_kind,action,resource,outcome,request_id,scope_kind,company_scope) VALUES ('console','fixture_multicompany','fixture','success',gen_random_uuid(),'companies',ARRAY[1,2]),('console','fixture_unclassified','fixture','success',gen_random_uuid(),'unknown',ARRAY[]::bigint[])");
  assert.match((await first.get('/administracao/auditoria')).text, /fixture_multicompany/);
  assert.doesNotMatch((await first.get('/administracao/auditoria')).text, /fixture_unclassified/);
  assert.equal((await act({action:'remove_company', user:alpha, role:'operator', company:2})).status, 200);
  assert.match((await first.get('/administracao/auditoria')).text, /fixture_multicompany/);
  assert.equal((await first.call('/api/esocial/consulta/competencias', {company_id:2})).status, 200);
  assert.equal((await act({action:'grant_company', user:alpha, role:'operator', company:2})).status, 200);

  const demotions = await Promise.all([
    act({ action: 'remove_global', user: gamma, role: 'administrator' }),
    second.post('/administracao/usuarios', { action: 'remove_global', user: alpha, role: 'administrator' }),
  ]);
  assert.deepEqual(demotions.map(result => result.status).sort(), [200, 403]);
  assert.equal(db("SELECT count(*) FROM auth.global_roles WHERE role='administrator'"), '1');
  // Either caller may win the demotion race. Restore the two fictional
  // administrators before the next, independently controlled scenario.
  db("INSERT INTO auth.global_roles SELECT id,'administrator' FROM auth.users WHERE login IN ('alpha.admin','gamma.office') ON CONFLICT DO NOTHING");

  function transaction() {
    const child = spawn('psql', ['-h', socketDir, '-p', pgPort, '-U', 'platform_owner', '-d', database,
      '-Atq', '-v', 'ON_ERROR_STOP=1']);
    const lines = createInterface({input: child.stdout})[Symbol.asyncIterator]();
    async function run(sql) {
      child.stdin.write(sql + '\n');
      child.stdin.write('\\echo completed_query\n');
      const values = [];
      for (;;) {
        const {value, done} = await lines.next();
        if (done) throw new Error('Test PostgreSQL command closed');
        if (value === 'completed_query') return values.join('\n');
        values.push(value);
      }
    }
    return {run, close() { child.stdin.end(); child.kill(); }};
  }
  async function waitBlocked(search) {
    const until = Date.now() + 5000;
    while (Date.now() < until) {
      const raw = db(search);
      if (/^[0-9]+$/.test(raw)) return Number(raw);
      await new Promise(setImmediate);
    }
    throw new Error('Expected PostgreSQL barrier was not reached');
  }


  const companyPath = '/api/registry/companies';
  const activeName = () => db('SELECT legal_name FROM core.companies WHERE id=1');
  const originalCompany = activeName();
  const waitFor = async (condition) => {
    const until = Date.now() + 8000;
    while (Date.now() < until) {
      if (condition()) return;
      await new Promise(setImmediate);
    }
    throw new Error('Expected transaction cleanup was not observed');
  };
  const poolLock = transaction();
  try {
    await poolLock.run('BEGIN;');
    const blocker = Number(await poolLock.run('SELECT pg_backend_pid();'));
    await poolLock.run('SELECT pg_advisory_xact_lock(21120);');
    const blocked = () => db("SELECT count(*) FROM pg_stat_activity WHERE usename='platform_app' AND " + blocker + "=ANY(pg_blocking_pids(pid))");
    const timeout = first.call(companyPath, {id:1, legal_name:'Timed-out fixture'});
    await waitFor(() => blocked() === '1');
    const timedOut = await timeout;
    assert.equal(timedOut.status, 409);
    assert.match(timedOut.text, /bloqueou a alteração/);
    assert.equal(activeName(), originalCompany);
    await first.evalPage(`(() => {
      const csrf = document.cookie.split('; ').find(v => v.startsWith(${JSON.stringify(cookies.csrf + '=')})).split('=')[1];
      window.fixtureCancellation = new AbortController();
      fetch('/api/registry/companies', {method:'POST',signal:window.fixtureCancellation.signal,
        headers:{'content-type':'application/json','x-platform-csrf':csrf,'x-esocial-request':'1'},
        body:JSON.stringify({id:1,legal_name:'Cancelled fixture'})}).catch(() => {});
    })()`);
    await waitFor(() => blocked() === '1');
    await first.evalPage('window.fixtureCancellation.abort()');
    await waitFor(() => blocked() === '0');
    assert.equal(activeName(), originalCompany);
    await poolLock.run('COMMIT;');
    assert.equal((await first.call(companyPath, {id:1,legal_name:originalCompany})).status, 200);
  } finally {
    poolLock.close();
  }

  if (process.env.IDENTITY_TEST_DEADLINE === '1') {
    db(`CREATE FUNCTION core.fixture_slow_company() RETURNS trigger LANGUAGE plpgsql AS $$
      BEGIN IF NEW.legal_name='Deadline fixture' THEN PERFORM pg_sleep(8); END IF; RETURN NEW; END $$;
      CREATE TRIGGER fixture_slow_company BEFORE UPDATE ON core.companies
        FOR EACH ROW EXECUTE FUNCTION core.fixture_slow_company()`);
    const stalled = await first.call(companyPath, {id:1, legal_name:'Deadline fixture'});
    assert.equal(stalled.status, 503);
    assert.match(stalled.text, /Confira o registro antes de tentar novamente/);
    assert.equal(activeName(), originalCompany);
    db('DROP TRIGGER fixture_slow_company ON core.companies; DROP FUNCTION core.fixture_slow_company()');
    assert.equal((await first.call(companyPath, {id:1,legal_name:originalCompany})).status, 200);
    console.log('Five-second transaction deadline rolled back the write and the pool recovered');
  }

  // The owner transaction deliberately uses reverse order on a fictional
  // company, so PostgreSQL must abort one of the two writers.
  const reversed = transaction();
  try {
    await reversed.run('BEGIN;');
    const blocker = Number(await reversed.run('SELECT pg_backend_pid();'));
    await reversed.run('SELECT id FROM core.companies WHERE id=1 FOR UPDATE;');
    const write = first.call(companyPath, {id:1, legal_name:'Deadlock fixture'});
    await waitBlocked("SELECT pid FROM pg_stat_activity WHERE usename='platform_app' AND " + blocker + "=ANY(pg_blocking_pids(pid))");
    let ownerRolledBack = false;
    try {
      await reversed.run('SELECT pg_advisory_xact_lock(21120); ROLLBACK;');
    } catch {
      ownerRolledBack = true;
    }
    const result = await write;
    assert.equal(result.status, ownerRolledBack ? 200 : 409);
    assert.equal(activeName(), ownerRolledBack ? 'Deadlock fixture' : originalCompany);
    assert.equal((await first.call(companyPath, {id:1,legal_name:originalCompany})).status, 200);
  } finally {
    reversed.close();
  }

  const adminLock = transaction();
  try {
    await adminLock.run('BEGIN;');
    await adminLock.run('SELECT pg_advisory_xact_lock(18745,1);');
    const timedOut = await act({action:'create', login:'retained.fixture'});
    assert.equal(timedOut.status, 409);
    assert.match(timedOut.text, /name="login" value="retained\.fixture"/);
    assert.equal(db("SELECT count(*) FROM auth.users WHERE login='retained.fixture'"), '0');
    await adminLock.run('ROLLBACK;');
  } finally { adminLock.close(); }
  const actor = "'alpha.admin'";
  const originalName = db('SELECT legal_name FROM core.companies WHERE id=1');
  const auditBefore = Number(db("SELECT count(*) FROM audit.events WHERE action='save_company' AND company_id=1"));
  const grant = transaction();
  try {
    await grant.run('BEGIN;');
    const guard = Number(await grant.run('SELECT pg_backend_pid();'));
    await grant.run("SELECT pg_advisory_xact_lock(hashtextextended(id::text,18745)) FROM auth.users WHERE login=" + actor + ';');
    const pending = first.call(companyPath, {id:1, legal_name:'Fixture rejected by grant revocation'});
    await waitBlocked("SELECT pid FROM pg_stat_activity WHERE usename='platform_app' AND " + guard + "=ANY(pg_blocking_pids(pid)) LIMIT 1");
    assert.equal((await second.call(companyPath, {
      id: 2, legal_name: 'Independent actor committed while another waited',
    })).status, 200);
    await grant.run("DELETE FROM auth.global_roles WHERE user_id=(SELECT id FROM auth.users WHERE login=" + actor + ") AND role='administrator'; DELETE FROM auth.company_roles WHERE user_id=(SELECT id FROM auth.users WHERE login=" + actor + ") AND company_id=1 AND role='operator'; COMMIT;");
    assert.equal((await pending).status, 403);
    assert.equal(db('SELECT legal_name FROM core.companies WHERE id=1'), originalName);
    assert.equal(Number(db("SELECT count(*) FROM audit.events WHERE action='save_company' AND company_id=1")), auditBefore);
    db("INSERT INTO auth.global_roles SELECT id,'administrator' FROM auth.users WHERE login=" + actor + "; INSERT INTO auth.company_roles SELECT id,1,'operator' FROM auth.users WHERE login=" + actor);
  } finally { grant.close(); }

  // Force the write to own its authorization lock, then wait behind the business lock.
  const business = transaction();
  const revoke = transaction();
  try {
    await business.run('BEGIN;');
    const registryGuard = Number(await business.run('SELECT pg_backend_pid();'));
    await business.run('SELECT pg_advisory_xact_lock(21120);');
    const pending = first.call(companyPath, {id:1, legal_name:'Fixture committed first'});
    const writer = await waitBlocked("SELECT pid FROM pg_stat_activity WHERE usename='platform_app' AND " + registryGuard + "=ANY(pg_blocking_pids(pid)) LIMIT 1");
    await revoke.run('BEGIN;');
    const revoker = Number(await revoke.run('SELECT pg_backend_pid();'));
    const revoking = revoke.run("UPDATE auth.sessions SET revoked_at=clock_timestamp() WHERE user_id=(SELECT id FROM auth.users WHERE login=" + actor + ") AND revoked_at IS NULL; COMMIT;");
    await waitBlocked('SELECT pid FROM pg_stat_activity WHERE pid=' + revoker + ' AND ' + writer + '=ANY(pg_blocking_pids(pid))');
    await business.run('COMMIT;');
    assert.equal((await pending).status, 200);
    await revoking;
    assert.equal(db('SELECT legal_name FROM core.companies WHERE id=1'), 'Fixture committed first');
    assert.equal(Number(db("SELECT count(*) FROM audit.events WHERE action='save_company' AND company_id=1")), auditBefore + 1);
    assert.equal((await first.call(companyPath, {id:1, legal_name:'Fixture rejected by session revocation'})).status, 401);
  } finally { business.close(); revoke.close(); }
  console.log('Bounded lock waits, cancellation cleanup, deadlock rollback and both HTTP authorization orderings passed');
  if (process.env.IDENTITY_TEST_SIGNAL_PID) {
    const pid = Number(process.env.IDENTITY_TEST_SIGNAL_PID);
    assert.ok(Number.isSafeInteger(pid) && pid > 1);
    await second.visit('/');
    process.kill(pid, 'SIGINT');
    for (let attempt = 0; attempt < 100; attempt++) {
      try { process.kill(pid, 0); } catch (error) {
        if (error.code === 'ESRCH') break;
        throw error;
      }
      await new Promise(resolve => setTimeout(resolve, 50));
    }
    assert.throws(() => process.kill(pid, 0), {code:'ESRCH'});
    console.log('SIGINT stopped the server while two Chromium contexts were open');
  }
  console.log(url.protocol.toUpperCase().slice(0, -1) + ' Chromium authentication, rotation, scope, CSRF, revocation, disabling, reset, throttle, session expiry, audit rollback and concurrent demotion passed in two browser contexts');
} finally {
  await first.close();
  await second.close();
  socket.close();
}
