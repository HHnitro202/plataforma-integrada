import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { setTimeout as pause } from 'node:timers/promises';

export async function stage2({ admin, employee, observe, db, enrollment, visitAgain }) {
  const password = 'Senha fictícia para validar a Etapa 2';
  const login = 'estagiario.ficticio';
  const reverse = process.env.IDENTITY_TEST_STAGE2_ORDER === 'company-first';
  const names = ['Aurora Contábil — Fictícia', 'Horizonte Fiscal — Fictícia'];
  const roots = ['12340000', '12340001'];
  const wait = async (page, expression) => {
    for (let i = 0; i < 100; i++) {
      try { if (await page.evalPage(expression)) return; } catch {}
      await pause(100);
    }
    throw new Error('Estado esperado ausente: ' + expression);
  };
  const open = async (page, path) => {
    await page.visit(path);
    await wait(page, `location.pathname===${JSON.stringify(path.split('?')[0])} && location.search===${JSON.stringify(path.includes('?') ? '?'+path.split('?')[1] : '')}`);
  };
  const submit = async (page, selector, values, submitter = 'button[type=submit],button') => {
    await wait(page, `!!document.querySelector(${JSON.stringify(selector)})`);
    await page.evalPage(`(() => {
      const form = document.querySelector(${JSON.stringify(selector)});
      for (const [key,value] of Object.entries(${JSON.stringify(values)})) {
        form.elements[key].value = value;
        form.elements[key].dispatchEvent(new Event('input', {bubbles:true}));
      }
      form.requestSubmit(form.querySelector(${JSON.stringify(submitter)}) || undefined);
    })()`);
  };
  const signIn = async (page, name) => {
    await open(page, '/entrar');
    await submit(page, 'form[action="/entrar"]', {login:name,password});
    await wait(page, 'location.pathname === "/" && !!document.querySelector(".layout")');
  };
  const activate = async (page, token) => {
    await open(page, '/ativar-conta');
    await submit(page, 'form[action="/ativar-conta"]', {token,password});
    await wait(page, 'location.pathname === "/entrar"');
  };
  const capture = async (page, name) => {
    const dir = process.env.IDENTITY_TEST_STAGE2_SCREENSHOTS;
    if (!dir) return;
    await mkdir(dir, {recursive:true});
    for (const [w,h] of [[1920,1080],[1366,768],[390,844]]) {
      await page.viewport(w,h);
      const within = await page.evalPage('document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1');
      assert.ok(within, name+' overflow '+w);
      await page.screenshot(dir+'/'+name+'-'+w+'x'+h+'.png',w,h);
    }
    await page.viewport(1366,768);
  };
  const assignments = (user) => db(`SELECT count(*) FROM auth.company_roles r JOIN auth.users u ON u.id=r.user_id WHERE u.login='${user}'`);
  const createAccount = async () => {
    await open(admin,'/administracao/usuarios');
    const fields = await admin.evalPage(`(() => {
      const f=document.querySelector('button[value=create]').form;
      return {company:!!f.elements.initial_company, roles:[...f.elements.initial_role.options].map(o=>o.value)};
    })()`);
    assert.deepEqual(fields, {company:false,roles:['','administrator']});
    await capture(admin, 'criar-conta');
    await submit(admin, 'main form[method=post]:has(button[value=create])',{login},'button[value=create]');
    await wait(admin, '!!document.querySelector("main output")');
    const code = await admin.evalPage('document.querySelector("main output").textContent.trim()');
    assert.match(code,/^[0-9a-f]{64}$/);
    assert.equal(assignments(login),'0');
    await activate(employee,code);
    await signIn(employee,login);
    assert.equal((await employee.get('/empresas')).status,403);
    assert.equal((await employee.get('/administracao')).status,403);
    assert.equal((await employee.get('/conta/sessoes')).status,200);
    assert.equal(await employee.evalPage(`document.querySelectorAll('.primary-nav a[href="/empresas"],.primary-nav a[href="/administracao"]').length`),0);
  };
  const companies = async () => {
    for (const [index, name] of names.entries()) {
      await open(admin,'/empresas');
      await wait(admin,`[...document.querySelectorAll('main button')].some(b=>b.textContent==='Salvar empresa' && !b.disabled)`);
      await admin.evalPage(`(() => {
        const name=document.querySelector('input[name=legal_name]');
        name.value=${JSON.stringify(name)};
        name.dispatchEvent(new Event('input',{bubbles:true}));
        const form=name.form;
        const type=form.querySelector('select:has(option[value=cnpj_root])');
        type.value='cnpj_root';
        type.dispatchEvent(new Event('change',{bubbles:true}));
      })()`);
      await wait(admin,`document.querySelector('select:has(option[value=cnpj_root])').value==='cnpj_root'`);
      await admin.evalPage(`(() => {
        const root=document.querySelector('[name=employer_number]').previousElementSibling;
        root.focus();
        root.value=${JSON.stringify(roots[index])};
        root.setSelectionRange(root.value.length,root.value.length);
        root.dispatchEvent(new Event('input',{bubbles:true}));
      })()`);
      await wait(admin,`document.querySelector('[name=employer_number]').value===${JSON.stringify(roots[index])}`);
      await admin.evalPage(`[...document.querySelectorAll('main button')].find(b=>b.textContent==='Salvar empresa').click()`);
      await wait(admin,`document.querySelector('main').innerText.includes('Empresa salva.')`);
      assert.equal(db(`SELECT legal_name FROM core.companies WHERE id=${index+1}`),name);
      assert.equal(assignments('alpha.admin'),'0');
    }
  };

  assert.equal(db('SELECT count(*) FROM core.companies'),'0');
  assert.equal(db('SELECT count(*) FROM auth.users'),'1');
  await activate(admin,enrollment);
  await signIn(admin,'alpha.admin');
  await observe.visit('/empresas');
  await wait(observe, 'location.pathname === "/entrar"');
  await signIn(observe,'alpha.admin');
  await open(observe,'/empresas');
  await wait(observe,`document.querySelector('main').innerText.includes('Nenhuma empresa encontrada.')`);
  await open(admin,'/empresas');
  await wait(admin,`document.querySelector('main').innerText.includes('Nenhuma empresa encontrada.') && !!document.querySelector('input[name=legal_name]')`);
  await capture(admin, 'empresas-vazio');
  const modules = ['/empresas','/departamento-pessoal/trabalhadores','/departamento-pessoal/importar-trabalhadores','/esocial/importar','/esocial/previa','/esocial/importacoes','/esocial/pendencias','/esocial/rubricas','/esocial/horas-extras/consulta','/administracao','/administracao/usuarios','/administracao/funcoes','/administracao/empresas','/administracao/sessoes','/administracao/processamentos','/administracao/auditoria','/administracao/seguranca','/administracao/saude','/administracao/configuracoes','/administracao/diagnostico','/administracao/ajuda'];
  for (const path of modules) assert.equal((await admin.get(path)).status,200,path);
  if (process.env.IDENTITY_TEST_BUILD_ID) {
    await open(admin, '/administracao/saude');
    assert.ok(await admin.evalPage(`document.querySelector('main').innerText.includes(${JSON.stringify(process.env.IDENTITY_TEST_BUILD_ID)})`));
  }
  assert.equal(db("SELECT count(*) FROM auth.permissions p WHERE NOT EXISTS (SELECT FROM auth.role_permissions rp WHERE rp.role='administrator' AND rp.permission=p.code)"),'0');

  if (reverse) { await companies(); await createAccount(); }
  else { await createAccount(); await companies(); }
  await open(observe,'/empresas?empresa=2');
  await wait(observe,`document.querySelector('input[name=legal_name]')?.value===${JSON.stringify(names[1])}`);
  assert.equal(assignments('alpha.admin'),'0');

  for (const [company, role] of [[1,'operator'],[2,'viewer']]) {
    await open(admin,'/administracao/empresas?company='+company);
    await admin.evalPage(`document.querySelector('details:has(textarea[name=users])').open=true`);
    await submit(admin,'main form:has(textarea[name=users])',{users:login,role},'button[value=grant]');
    await wait(admin,`document.querySelector('main').innerText.includes(${JSON.stringify(login)})`);
    assert.equal(db(`SELECT role FROM auth.company_roles r JOIN auth.users u ON u.id=r.user_id WHERE u.login='${login}' AND r.company_id=${company}`),role);
    if (company === 1) {
      await open(employee,'/esocial/horas-extras/consulta');
      await wait(employee,`document.querySelector('.working-company summary').innerText.includes(${JSON.stringify(names[0])})`);
      assert.equal((await employee.call('/api/esocial/consulta/competencias',{company_id:2})).status,403);
    }
  }
  assert.equal(assignments(login),'2');
  assert.equal(assignments('alpha.admin'),'0');
  assert.equal((await admin.post('/administracao/empresas',{users:login,role:'viewer',company:999999,operation:'grant'})).status,403);
  assert.equal(assignments(login),'2');
  await capture(admin, 'acesso-empresas');
  await open(employee,'/empresas?empresa=1');
  await wait(employee,`document.querySelector('input[name=legal_name]')?.value===${JSON.stringify(names[0])} && [...document.querySelectorAll('main button')].some(b=>b.textContent==='Salvar empresa')`);
  const edited = names[0] + ' Atualizada';
  await employee.evalPage(`(() => {
    const field=document.querySelector('input[name=legal_name]');
    field.value=${JSON.stringify(edited)};
    field.dispatchEvent(new Event('input',{bubbles:true}));
    [...document.querySelectorAll('main button')].find(b=>b.textContent==='Salvar empresa').click();
  })()`);
  await wait(employee,`document.querySelector('main').innerText.includes('Empresa salva.')`);
  assert.equal(db('SELECT legal_name FROM core.companies WHERE id=1'),edited);
  await open(employee,'/empresas?empresa=2');
  await wait(employee,`document.querySelector('input[name=legal_name]')?.value===${JSON.stringify(names[1])}`);
  assert.equal(await employee.evalPage(`[...document.querySelectorAll('main button')].some(b=>b.textContent==='Salvar empresa')`),false);
  assert.equal((await employee.call('/api/registry/companies',{id:2,legal_name:'Escrita recusada'})).status,403);
  assert.equal(db('SELECT legal_name FROM core.companies WHERE id=2'),names[1]);
  await capture(employee,'empresa-leitura');
  await wait(employee,`!!document.querySelector('.primary-nav a[href="/esocial/horas-extras/consulta?empresa=2"]')`);
  await employee.evalPage(`document.querySelector('.primary-nav a[href="/esocial/horas-extras/consulta?empresa=2"]').click()`);
  await wait(employee,`location.pathname==='/esocial/horas-extras/consulta' && location.search==='?empresa=2'`);
  await wait(employee,`document.querySelector('.working-company summary').innerText.includes(${JSON.stringify(names[1])})`);
  await capture(employee,'consulta-contexto');

  await open(admin,'/empresas?empresa=2');
  await wait(admin,`document.querySelector('input[name=legal_name]')?.value===${JSON.stringify(names[1])} && [...document.querySelectorAll('main button')].some(b=>b.textContent==='Salvar empresa')`);
  await visitAgain();
  await open(employee,'/empresas?empresa=2');
  await wait(employee,`document.querySelector('input[name=legal_name]')?.value===${JSON.stringify(names[1])}`);
  assert.equal(await employee.evalPage(`[...document.querySelectorAll('main button')].some(b=>b.textContent==='Salvar empresa')`),false);
  await open(admin,'/empresas?empresa=2');
  await wait(admin,`[...document.querySelectorAll('main button')].some(b=>b.textContent==='Salvar empresa')`);
  assert.equal(assignments('alpha.admin'),'0');
  assert.equal(assignments(login),'2');

  const grant = (company, role, operation) => admin.post('/administracao/empresas',{users:login,company,role,operation});
  assert.equal((await grant(1,'operator','remove')).status,200);
  assert.equal((await employee.call('/api/esocial/consulta/competencias',{company_id:1})).status,403);
  assert.equal((await employee.get('/esocial/importacoes')).status,200);
  for (const path of ['/esocial/importar','/esocial/rubricas','/esocial/pendencias']) {
    assert.equal((await employee.get(path)).status,403,path);
  }
  await open(employee,'/empresas?empresa=2');
  await wait(employee,`document.querySelector('input[name=legal_name]')?.value===${JSON.stringify(names[1])}`);
  assert.equal(await employee.evalPage(`[...document.querySelectorAll('main button')].some(b=>b.textContent==='Salvar empresa')`),false);
  assert.equal((await grant(1,'operator','grant')).status,200);
  assert.equal((await grant(2,'operator','grant')).status,200);
  for (const company of [1,2]) {
    await open(employee,'/empresas?empresa='+company);
    await wait(employee,`[...document.querySelectorAll('main button')].some(b=>b.textContent==='Salvar empresa' && !b.disabled)`);
  }
  assert.equal((await grant(2,'operator','remove')).status,200);
  db("INSERT INTO core.companies(legal_name) SELECT 'Z Empresa fictícia ' || lpad(n::text,3,'0') FROM generate_series(1,105) n");
  await open(admin,'/empresas');
  await wait(admin,`[...document.querySelectorAll('main button')].some(b=>b.textContent==='Próxima' && !b.disabled)`);
  await admin.evalPage("document.querySelector('.working-company details').open=true");
  for(let page=1; page<=4; page++) {
    await admin.evalPage(`[...document.querySelectorAll('.working-company button')].find(b=>b.textContent==='Próxima').click()`);
    const low=(page*25-1).toString().padStart(3,'0');
    await wait(admin,`document.querySelector('.working-company ul').textContent.includes('Z Empresa fictícia ${low}')`);
  }
  await admin.evalPage(`(() => {
    const field=document.querySelector('.working-company input[type=search]');
    field.value='Z Empresa fictícia 105';
    field.dispatchEvent(new Event('input',{bubbles:true}));
    field.form.requestSubmit();
  })()`);
  await wait(admin,`document.querySelector('.working-company ul').textContent.trim()==='Z Empresa fictícia 105'`);
  await capture(admin,'busca-paginada');
  const byRegistration = await admin.call('/api/working-companies',{area:'Registry',company:null,text:'12.340.001',offset:0});
  assert.equal(byRegistration.status,200);
  assert.deepEqual(JSON.parse(byRegistration.text).choices.map(row=>row.company.id),[2]);
  await open(admin,'/departamento-pessoal/trabalhadores?empresa=107');
  await wait(admin,`document.querySelector('.working-company summary').innerText.includes('Z Empresa fictícia 105')`);
  await capture(admin,'trabalhadores-contexto');
  await admin.evalPage(`(() => {
    document.querySelector('.working-company details').open=true;
    const worker=document.querySelector('.registry-toolbar input');
    worker.value='Filtro preservado';
    worker.dispatchEvent(new Event('input',{bubbles:true}));
    [...document.querySelectorAll('.working-company button')].find(b=>b.textContent==='Próxima').click();
  })()`);
  await wait(admin,`document.querySelector('.working-company ul').textContent.includes('Z Empresa fictícia 024')`);
  assert.equal(await admin.evalPage("document.querySelector('.registry-toolbar input').value"),'Filtro preservado');
  const forged = await employee.call('/api/working-companies',{area:'Registry',company:107,text:'Z Empresa fictícia',offset:0});
  assert.equal(forged.status,200);
  assert.deepEqual(JSON.parse(forged.text).choices,[]);
  assert.equal(JSON.parse(forged.text).active,null);
  assert.equal(db('SELECT count(*) FROM core.companies'),'107');

  db("INSERT INTO auth.users(id,login) SELECT gen_random_uuid(),'lote.' || lpad(n::text,3,'0') FROM generate_series(1,21) n");
  const batch = Array.from({length:21},(_,index)=>'lote.'+String(index+1).padStart(3,'0'));
  await open(admin,'/administracao/empresas?company=2');
  await admin.evalPage(`document.querySelector('details:has(textarea[name=users])').open=true`);
  await submit(admin,'main form:has(textarea[name=users])',{users:batch.slice(0,20).join('\n'),role:'viewer'},'button[value=grant]');
  await wait(admin,`document.querySelector('main').innerText.includes('lote.020')`);
  const batchCount = () => db("SELECT count(*) FROM auth.company_roles r JOIN auth.users u ON u.id=r.user_id WHERE u.login LIKE 'lote.%' AND r.company_id=2 AND r.role='viewer'");
  assert.equal(batchCount(),'20');
  assert.equal((await admin.post('/administracao/empresas',{users:batch.join('\n'),role:'viewer',company:2,operation:'grant'})).status,400);
  assert.equal(batchCount(),'20');
  assert.equal(db("SELECT count(*) FROM audit.events a JOIN auth.users u ON a.target=u.id::text WHERE a.action='grant_company' AND a.company_id=2 AND u.login LIKE 'lote.%'"),'20');
  for (const [path,title,busy,name] of [
    ['/esocial/rubricas?empresa=2','Catálogos de rubricas','Carregando catálogos','rubricas-contexto'],
    ['/esocial/pendencias?empresa=2','Pendências do eSocial','Consultando','pendencias-contexto'],
    ['/esocial/importar','Importar eventos eSocial','Carregando importações','importacao'],
    ['/esocial/importacoes','Histórico de importações','Carregando importações','historico'],
  ]) {
    await open(admin,path);
    await wait(admin,`document.querySelector('h1')?.textContent===${JSON.stringify(title)} && !document.querySelector('main').innerText.includes(${JSON.stringify(busy)})`);
    if (path.includes('?')) {
      await wait(admin,`document.querySelector('.working-company summary').innerText.includes(${JSON.stringify(names[1])})`);
    }
    await capture(admin,name);
    if (name==='pendencias-contexto') {
      await admin.viewport(390,844);
      assert.ok(await admin.evalPage(`(() => {
        const region=document.querySelector('.payroll-table-wrap');
        return region.scrollWidth > region.clientWidth && document.documentElement.scrollWidth <= document.documentElement.clientWidth+1;
      })()`));
      await admin.viewport(1366,768);
    }
  }
  console.log('Etapa 2: onboarding no Chromium, matriz de módulos, dois perfis e reinício confirmados. Ordem: '+(reverse?'empresas primeiro':'conta primeiro'));
}
