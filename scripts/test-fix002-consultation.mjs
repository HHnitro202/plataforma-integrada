import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import { setTimeout as pause } from 'node:timers/promises';

const path = '/api/esocial/consulta';
const query = {company_id:1, first:'2025-06', last:'2025-08', coverage:'all', reference_profile:true};
const rates = {default:{}, zero:{rate:'0'}, precise:{rate:'0.0234567890123456789'}, elapsed:{average_method:'elapsed'}};

function seed(db) {
  db(`
  INSERT INTO core.companies(legal_name) VALUES ('Aurora Fictícia'),('Horizonte Fictícia');
  INSERT INTO core.company_identifiers(kind,number,company_id) VALUES ('1','12340000',1),('1','12340001',2);
  INSERT INTO core.people(cpf,name) VALUES ('00000000001','Pessoa Fictícia'),('00000000002','Pessoa com zero'),('00000000003','Pessoa sem folha');
  INSERT INTO esocial.employment_relationships(company_id,person_id,matricula,admission)
    VALUES (1,1,'FICT-A','2025-01-01'),(1,2,'FICT-B','2025-01-01'),(1,3,'FICT-C','2025-01-01');
  INSERT INTO esocial.imported_event_documents SELECT repeat(n::text,64), '{}'::jsonb FROM generate_series(1,3) n;
  INSERT INTO esocial.remuneration_events(xml_hash,employer_kind,employer_number,environment,competence,assessment,cpf,kind,header)
    VALUES (repeat('1',64),'1','12340000','1','2025-06','1','00000000001','remuneration','{}'),
           (repeat('2',64),'1','12340000','1','2025-08','1','00000000001','remuneration','{}'),
           (repeat('3',64),'1','12340000','1','2025-06','1','00000000002','remuneration','{}');
  INSERT INTO esocial.remuneration_decisions(xml_hash,state)
    SELECT repeat(n::text,64),'effective' FROM generate_series(1,3) n;
  INSERT INTO esocial.remuneration_items(xml_hash,ordinal,period_kind,period,matricula,code,rubric_table,amount,quantity,natures)
    VALUES (repeat('1',64),1,'monthly','2025-06','FICT-A','42','TAB',10.13,2.25,'[]'),
           (repeat('2',64),1,'monthly','2025-08','FICT-A','42','TAB',20.31,NULL,'[]'),
           (repeat('3',64),1,'monthly','2025-06','FICT-B','42','TAB',0,0,'[]');
  `);
}

async function wait(page, expression) {
  for (let i=0; i<100; i++) {
    try { if (await page.evalPage(expression)) return; } catch {}
    await pause(80);
  }
  throw new Error('Expected browser state: '+expression);
}

async function capture(page, dir, name, anchor) {
  for (const [w,h] of [[1920,1080],[1366,768],[390,844]]) {
    await page.viewport(w,h);
    if (anchor) await page.evalPage(anchor);
    assert.ok(await page.evalPage('document.documentElement.scrollWidth <= document.documentElement.clientWidth+1'));
    await page.screenshot(`${dir}/${name}-${w}x${h}.png`,w,h);
  }
  await page.viewport(1366,768);
}

async function captureResults(first, dir) {
  await first.visit('/esocial/horas-extras/consulta?empresa=1');
  await wait(first, `[...document.querySelectorAll('select option')].some(o=>o.value==='2025-06/2025-08')`);
  await first.evalPage(`(() => {
    const field=document.querySelector('select:has(option[value="2025-06/2025-08"])');
    field.value='2025-06/2025-08'; field.dispatchEvent(new Event('change',{bubbles:true}));
    const percentage=[...document.querySelectorAll('label')].find(l=>l.textContent.includes('Percentual'))?.querySelector('input');
    percentage.value='4,5'; percentage.dispatchEvent(new Event('input',{bubbles:true}));
    const profile=document.querySelector('select:has(option[value="reference"])');
    profile.value='reference'; profile.dispatchEvent(new Event('change',{bubbles:true}));
  })()`);
  await wait(first,`[...document.querySelectorAll('input[type=month]')].map(i=>i.value).join('/')==='2025-06/2025-08'`);
  await first.evalPage(`document.querySelector('.consultation-page form').requestSubmit()`);
  try {
    await wait(first,`document.querySelector('.consultation-applied')?.innerText.includes('Divisor mensal: 3')`);
  } catch (error) {
    console.error(await first.evalPage("document.querySelector('main')?.innerText.slice(0,1500)"));
    throw error;
  }
  await capture(first,dir,'consulta-aplicada');
  await first.evalPage(`[...document.querySelectorAll('.consultation-page button')].find(b=>b.textContent.trim()==='Pessoa Fictícia').click()`);
  await wait(first,`document.querySelector('main').innerText.includes('Ver todos os itens originais')`);
  await capture(first,dir,'consulta-detalhe', `[...document.querySelectorAll('button')].find(b=>b.textContent==='Fechar detalhes')?.parentElement.scrollIntoView()`);
}

async function verifyRevocation(second, db, lock) {
  const count = () => db("SELECT count(*) FROM audit.events WHERE action='export_xlsx' AND company_id=1");
  const before = count();
  await lock.run('BEGIN;');
  const pid = Number(await lock.run('SELECT pg_backend_pid();'));
  await lock.run("SELECT pg_advisory_xact_lock(hashtextextended(id::text,18745)) FROM auth.users WHERE login='consulta.ficticia';");
  const pending = second.call(path+'/exportar/xlsx',query);
  try {
    const until = Date.now()+8000;
    for (;;) {
      const blocked = db("SELECT EXISTS(SELECT FROM pg_stat_activity WHERE usename='platform_app' AND "+pid+"=ANY(pg_blocking_pids(pid)))");
      if (blocked === 't') break;
      if (Date.now()>until) throw new Error('Export did not reach the authorization guard');
      await pause(35);
    }
    await lock.run("DELETE FROM auth.company_roles WHERE company_id=1 AND user_id IN (SELECT id FROM auth.users WHERE login='consulta.ficticia'); COMMIT;");
    assert.equal((await pending).status,403);
    assert.equal(count(),before);
    assert.equal((await second.call(path+'/tela',query)).status,403);
  } finally {
    lock.close();
  }
}

async function verifyObsoleteResponse(page) {
  await page.evalPage(`(() => {
    const send = window.fetch.bind(window);
    window.fetch = async (...args) => {
      const response = await send(...args);
      if (!response.url.endsWith('/api/esocial/consulta/tela')) return response;
      return new Promise(resolve => {
        window.releaseDelayedReport = () => resolve(response);
      });
    };
    document.querySelector('.consultation-page form').requestSubmit();
  })()`);
  await wait(page, "typeof window.releaseDelayedReport === 'function'");
  await page.evalPage(`[...document.querySelectorAll('.working-company button')].find(b=>b.textContent==='Horizonte Fictícia').click()`);
  await wait(page, `location.search==='?empresa=2' && document.querySelector('main').innerText.includes('Nenhuma competência com remuneração efetiva')`);
  await page.evalPage('window.releaseDelayedReport()');
  await pause(250);
  assert.equal(await page.evalPage("!!document.querySelector('.consultation-applied')"),false);
}

export async function consultation({ mode, dir, first, second, db, enrollment, login, redeem, secretFrom, transaction }) {
  seed(db);
  await mkdir(dir,{recursive:true,mode:0o700});
  const password = 'Senha fictícia de consulta FIX-002';
  assert.equal((await redeem(first,enrollment,password)).url,'/entrar');
  assert.equal((await login(first,'alpha.admin',password)).url,'/');
  for (const [name,rate] of Object.entries(rates)) {
    const body = {...query,...rate};
    const report = await first.call(path,body);
    assert.equal(report.status,200);
    assert.equal(report.cache,'no-store');
    const result=JSON.parse(report.text);
    assert.equal(result.monthly_totals[1].figures,null);
    assert.ok(result.workers.some(row=>row.totals?.value==='0'));
    assert.ok(result.workers.some(row=>row.totals===null));
    const book=await first.download(path+'/exportar/xlsx', body);
    assert.equal(book.status,200);
    await writeFile(`${dir}/${mode}-${name}.json`,report.text,{mode:0o600});
    await writeFile(`${dir}/${mode}-${name}.xlsx`,Buffer.from(book.bytes),{mode:0o600});
  }
  await captureResults(first,dir);
  if (mode==='baseline') return;

  assert.deepEqual(JSON.parse((await first.call(path+'/competencias',{company_id:1})).text),['2025-06','2025-08']);
  const choices = await first.call(path+'/periodos',{company_id:1});
  assert.equal(choices.status,200);
  assert.equal(JSON.parse(choices.text).presets[0].label,'2025');
  const textRate = { ...query, percentage_input:'2,34567890123456789' };
  const shown = await first.call(path+'/tela',textRate);
  assert.equal(shown.status,200);
  assert.equal(shown.cache,'no-store');
  const money=JSON.parse(shown.text);
  assert.equal(money.totals.value,'R$\u00a030,44');
  assert.equal(money.monthly_totals[1].figures.value,'—');
  assert.equal((await first.call(path+'/tela',{...textRate,rate:'0'})).status,400);
  assert.equal((await first.call(path+'/exportar/xlsx',{...textRate,rate:'0'})).status,400);
  assert.equal((await first.call(path+'/tela', {...query, last:'2030-06'})).status,400);
  assert.equal((await first.call(path+'/tela', {...query, last:'2030-05'})).status,200);
  const book=await first.download(path+'/exportar/xlsx',textRate);
  assert.equal(book.status,200);
  await writeFile(`${dir}/integrated-text.xlsx`,Buffer.from(book.bytes),{mode:0o600});

  const newAccount=await first.post('/administracao/usuarios',{action:'create',login:'consulta.ficticia'});
  const code=secretFrom(newAccount);
  assert.ok(code);
  assert.equal((await first.post('/administracao/empresas',{users:'consulta.ficticia',company:1,role:'viewer',operation:'grant'})).status,200);
  assert.equal((await redeem(second,code,password)).url,'/entrar');
  assert.equal((await login(second,'consulta.ficticia',password)).url,'/');
  await second.visit('/esocial/horas-extras/consulta?empresa=1');
  await wait(second,`document.querySelector('.working-company summary')?.innerText.includes('Aurora Fictícia')`);
  for (const route of ['/periodos','/tela','/competencias','']) {
    assert.equal((await second.call(path+route,{...query,company_id:2})).status,403,route);
    assert.equal((await second.call(path+route,query)).status,200,route);
  }
  assert.equal((await second.call(path+'/tela',query,'forged')).status,403);
  assert.equal((await second.call(path+'/exportar/xlsx',query)).status,403);
  assert.equal((await first.post('/administracao/empresas',{users:'consulta.ficticia',company:1,role:'operator',operation:'grant'})).status,200);
  await verifyRevocation(second,db,transaction());
  await verifyObsoleteResponse(first);
  console.log('FIX-002: authenticated consultation, foreign company denied, export revalidated, and browser evidence recorded');
}
