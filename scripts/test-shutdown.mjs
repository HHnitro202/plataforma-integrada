// Run against a migrated disposable database with deploy/db-worker-grants.sql applied.
import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { connect } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as pause } from 'node:timers/promises';

const socket = process.env.IDENTITY_TEST_PG_SOCKET;
const port = process.env.IDENTITY_TEST_PG_PORT;
const database = 'identity_shutdown_worker_test';
assert.match(socket, /^\/tmp\/.+\/multi-user-tools\/socket$/);
assert.match(port, /^\d{4,5}$/);
const args = ['-h', socket, '-p', port, '-U', 'platform_owner', '-d', database, '-XAtq', '-v', 'ON_ERROR_STOP=1'];
const db = sql => execFileSync('psql', [...args, '-c', sql], {encoding:'utf8'}).trim();
assert.equal(db('SELECT current_database()'), database);
const scratch = await mkdtemp(join(tmpdir(), 'platform-shutdown-fixture-'));
const address = '127.0.0.1:18098';
const origin = 'http://' + address;
const url = role => 'postgresql://' + role + '@localhost/' + database +
  '?host=' + encodeURIComponent(socket) + '&port=' + port;
const children = new Set();

function start(script, args, env) {
  const child = spawn(script, args, {env, stdio:['pipe','pipe','pipe']});
  children.add(child);
  let log = '';
  for (const stream of [child.stdout, child.stderr]) stream.on('data', data => log += data);
  const done = new Promise((resolve, reject) => {
    child.once('error', reject);
    child.once('close', (code, signal) => {
      children.delete(child);
      resolve({code, signal, log});
    });
  });
  return {child, done, log:() => log};
}

async function until(check, timeout = 10000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    if (await check()) return;
    await pause(40);
  }
  assert.fail('Timed out waiting for the disposable test server or database state');
}

async function waitForExit(task, timeout) {
  const controller = new AbortController();
  try {
    return await Promise.race([
      task.done,
      pause(timeout, undefined, {signal:controller.signal}).then(() => assert.fail('Server did not exit within its shutdown deadline')),
    ]);
  } finally {
    controller.abort();
  }
}

async function server({worker = false, args = [], binary = './target/debug/platform-web'} = {}) {
  const task = start(binary, args, {
    ...process.env,
    CREDENTIALS_DIRECTORY: undefined,
    DATABASE_URL: url('platform_app'),
    PLATFORM_WORKER_DATABASE_URL: worker ? url('platform_worker') : '',
    ESOCIAL_STORAGE_DIR: scratch,
    ESOCIAL_IMPORT_DIR: '',
    LEPTOS_ENV: 'DEV',
    LEPTOS_SITE_ADDR: address,
    PLATFORM_LISTEN_ADDR: address,
    PLATFORM_AUTH_ORIGIN: origin,
    PLATFORM_CLIENTS: '127.0.0.1',
    PLATFORM_TRANSPORT: 'http',
    PLATFORM_SHUTDOWN_SECONDS: '2',
  });
  await until(async () => {
    assert.equal(task.child.exitCode, null, task.log());
    return await fetch(origin + '/health/live', {signal:AbortSignal.timeout(500)})
      .then(response => response.ok, () => false);
  });
  return task;
}

try {
  const idle = await server();
  idle.child.kill('SIGTERM');
  assert.equal((await waitForExit(idle, 3000)).code, 0);
  console.log('Idle web-only server handled SIGTERM and released the port');

  const active = await server();
  const connection = connect(18098, '127.0.0.1');
  const closed = new Promise(resolve => connection.once('close', resolve));
  connection.on('error', () => {});
  await once(connection, 'connect');
  await new Promise((resolve, reject) => connection.write(
    'GET /health/live HTTP/1.1\r\nHost: ' + address + '\r\n',
    error => error ? reject(error) : resolve(),
  ));
  active.child.kill('SIGINT');
  assert.equal((await waitForExit(active, 3500)).code, 0);
  await closed;
  console.log('SIGINT closed an active HTTP connection and released the port');

  const worker = await server({worker:true, args:['--dev']});
  await until(() => /Starting eSocial import processor/.test(worker.log()));
  worker.child.kill('SIGINT');
  assert.equal((await waitForExit(worker, 3500)).code, 0);
  await until(() => db("SELECT count(*) FROM pg_stat_activity WHERE usename='platform_worker' AND datname=current_database()") === '0');
  console.log('Integrated idle worker released its database connections');

  const source = (await readFile('tests/support/remuneration.rs','utf8'))
    .match(/REMUNERATION: &str = r#"([\s\S]*?)"#;/)[1]
    .replace('<pay:ideEvento>', '<pay:ideEvento><pay:tpAmb>1</pay:tpAmb>');
  const size = Buffer.byteLength(source);
  const hash = createHash('sha256').update(source).digest('hex');
  const id = randomUUID();
  await writeFile(join(scratch,id), source, {mode:0o600});
  db(`INSERT INTO core.companies(legal_name) VALUES ('Fictional shutdown test company') ON CONFLICT DO NOTHING;
    WITH q AS (INSERT INTO jobs.queue(kind) VALUES ('esocial.archive') RETURNING id),
      i AS (INSERT INTO esocial.archive_imports(id,job_id,source,state,source_bytes,reserved_bytes,source_hash)
        SELECT '${id}',id,'upload','queued',${size},${size},'${hash}' FROM q RETURNING job_id)
    INSERT INTO jobs.legacy_publication_approvals(job_id,source_hash) SELECT job_id,'${hash}' FROM i`);
  const holder = start('psql', args, process.env);
  holder.child.stdin.write("SELECT pg_advisory_lock(21123); SELECT 'ready';\n");
  await until(() => holder.log().includes('ready'));
  const inflight = await server({worker:true,args:['--dev']});
  const snapshot = () => db(`SELECT state||':'||attempts FROM esocial.archive_imports WHERE id='${id}'`);
  await until(() => snapshot() === 'running:1' && db("SELECT count(*) FROM pg_stat_activity WHERE datname=current_database() AND usename='platform_worker' AND cardinality(pg_blocking_pids(pid))>0") === '1');
  inflight.child.kill('SIGTERM');
  const interrupted = await waitForExit(inflight, 3500);
  assert.equal(interrupted.code, 0);
  assert.match(interrupted.log, /shutdown deadline reached/);
  assert.equal(snapshot(), 'running:1');
  assert.equal(db('SELECT count(*) FROM esocial.remuneration_events'), '0');
  await until(() => db("SELECT count(*) FROM pg_stat_activity WHERE usename='platform_worker' AND datname=current_database()") === '0');
  holder.child.stdin.end('SELECT pg_advisory_unlock(21123);\n');
  assert.equal((await waitForExit(holder, 3000)).code, 0);
  const restart = await server({worker:true,args:['--dev']});
  await until(() => snapshot() === 'completed:2' && db('SELECT count(*) FROM esocial.remuneration_events') === '1');
  restart.child.kill('SIGINT');
  assert.equal((await waitForExit(restart, 3500)).code, 0);
  console.log('Shutdown rolled back a blocked publication; restart recovered one published event');
} finally {
  for (const child of children) child.kill('SIGKILL');
  await rm(scratch, {recursive:true, force:true});
}
