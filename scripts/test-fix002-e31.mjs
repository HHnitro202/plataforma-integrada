import assert from 'node:assert/strict';
import { mkdir, readFile } from 'node:fs/promises';
import { setTimeout as pause } from 'node:timers/promises';

const ROUTE = '/esocial/horas-extras/consulta?empresa=1&modo=conferencia';
const PREVIEW = '/api/esocial/medias/conferir';
const SAVE = '/api/esocial/medias/revisao';
const resolutions = [[1920, 1080], [1366, 768], [390, 844]];
const password = 'Senha fictícia conferência E3.1';
const windowInput = {
  empresa:1, finalidade:'conferencia_ferias', referencia:'2025-05-05',
  inicio_calculo:'2025-04-20', fim_calculo:'2026-04-19'
};

async function wait(page, expression) {
  for (let i=0; i<140; i++) {
    try { if (await page.evalPage(expression)) return; } catch {}
    await pause(65);
  }
  const pageText = await page.evalPage('document.querySelector("main")?.innerText.slice(0,1600)');
  throw new Error(`Estado esperado: ${expression}\n${pageText}`);
}

const findButton = (name, scope = 'main') =>
  `[...document.querySelectorAll(${JSON.stringify(scope + ' button')})].find(b=>b.textContent.trim()===${JSON.stringify(name)} && b.offsetParent!==null)`;

async function click(page, name, scope) {
  const locator = findButton(name, scope);
  await wait(page, `!!(${locator} && !${locator}.disabled)`);
  await page.evalPage(`${locator}.click()`);
}

async function field(page, label, value, event = 'input') {
  const locator = `[...document.querySelectorAll('main label')].find(l=>l.textContent.trim().startsWith(${JSON.stringify(label)}) && l.offsetParent!==null)?.querySelector('input,select,textarea')`;
  await wait(page, `!!${locator}`);
  assert.equal(await page.evalPage(`(() => {
    const input=${locator};
    input.value=${JSON.stringify(value)};
    input.dispatchEvent(new Event(${JSON.stringify(event)},{bubbles:true}));
    return input.value;
  })()`), value);
}

async function selectMonth(page, month, value) {
  await page.evalPage(`(() => {
    const input=document.querySelector('select[aria-label="Decisão para ${month}"]');
    input.value=${JSON.stringify(value)};
    input.dispatchEvent(new Event('change',{bubbles:true}));
  })()`);
}

async function capture(page, directory, name, anchor) {
  for (const [width,height] of resolutions) {
    await page.viewport(width,height);
    await page.evalPage(anchor);
    await wait(page, 'document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1');
    await page.screenshot(`${directory}/${name}-${width}x${height}.png`, width, height);
  }
  await page.viewport(1366,768);
}

async function setup(page) {
  await page.visit(ROUTE);
  await wait(page, `document.querySelector('.working-company summary')?.innerText.includes('Aurora Contábil Fictícia')`);
  await field(page,'Catálogo de rubricas','1','change');
  await field(page,'Perfil de cálculo','1','change');
  await field(page,'Finalidade','conferencia_ferias','change');
  for (const [label,value] of [['Data de referência','2025-05-05'],['Início do cálculo','2025-04-20'],['Fim do cálculo','2026-04-19']]) {
    await field(page,label,value);
  }
  await field(page,'Nome ou matrícula','E3-A');
  await click(page,'Buscar vínculos');
  await click(page,'Adicionar','.averages-page');
  await click(page,'Consultar vínculos','.averages-page');
  await wait(page,`document.querySelectorAll('.averages-months tbody tr').length===13`);
}

async function preview(page, ids, draft = null) {
  const result = await page.call(PREVIEW, {
    janela:windowInput, configuracao:{catalog_id:1,profile_id:1},
    vinculos:ids.map(vinculo=>({vinculo,rascunho:draft}))
  });
  assert.equal(result.status,200,result.text);
  return JSON.parse(result.text);
}

export async function payrollReview({first, second, db, enrollment, login, redeem, secretFrom, restart, directory}) {
  db(await readFile(new URL('../tests/support/payroll_e3.sql',import.meta.url),'utf8'));
  db('DELETE FROM esocial.company_catalogs WHERE company_id=1');
  await mkdir(directory,{recursive:true,mode:0o700});
  assert.equal((await redeem(first,enrollment,password)).url,'/entrar');
  assert.equal((await login(first,'alpha.admin',password)).url,'/');
  await first.visit('/esocial/medias?empresa=1');
  await wait(first, `document.querySelector('.consultation-modes [aria-pressed="true"]')?.textContent.includes('Conferência')`);
  await setup(first);

  const sourceFingerprint = () => db(`SELECT md5(string_agg(row_to_json(e)::text,'/' ORDER BY e.xml_hash,e.ordinal))
      FROM esocial.effective_remuneration e`);
  const unchanged = sourceFingerprint();
  assert.equal((await preview(first,[])).vinculos.length,0);
  assert.equal((await preview(first,[1,2,...Array.from({length:30},(_,i)=>i+5)])).vinculos.length,32);
  assert.equal((await first.call(PREVIEW,{janela:windowInput,vinculos:[{vinculo:3}]})).status,403);

  assert.equal(await first.evalPage(`Array.from(document.querySelectorAll('.averages-months tbody tr')).slice(1,3).map(r=>r.cells[2].innerText).join('/')`),'27/3');
  await first.evalPage(`document.querySelector('.averages-page .consultation-configuration').open=true`);
  await wait(first,`document.querySelector('.averages-page .consultation-configuration').innerText.includes('Seleção explícita')`);
  await capture(first,directory,'consulta-configuracao',`document.querySelector('.averages-page .consultation-configuration').scrollIntoView({block:'start'})`);
  await first.evalPage(`document.querySelector('.averages-page .consultation-configuration').open=false`);
  await capture(first,directory,'consulta-conferencia','window.scrollTo(0,0)');

  await click(first,'Incluir candidatas sem decisão');
  await selectMonth(first,'2026-04','excluir');
  await click(first,'Recalcular');
  await wait(first, `document.querySelector('.averages-means')?.innerText.includes('91,67')`);
  await first.evalPage(`${findButton('Histórico de horas extras')}.focus()`);
  await first.press('Enter');
  await wait(first,`document.querySelector('.consultation-mode.averages-page').hidden`);
  await click(first,'Conferência por vínculo','.consultation-modes');
  await wait(first,`document.querySelector('select[aria-label="Decisão para 2026-04"]').value==='excluir'`);
  await selectMonth(first,'2025-06','excluir');
  await field(first,'Método de divisor','ocorrencias','change');
  await click(first,'Recalcular');
  await wait(first,`document.querySelector('.averages-means')?.innerText.includes('100,00')`);
  await field(first,'Método de divisor','fixo','change');
  await field(first,'Valor do divisor fixo','10,5');
  await click(first,'Recalcular');
  await wait(first,`document.querySelector('.averages-means')?.innerText.includes('95,24')`);
  await capture(first,directory,'consulta-competencias',`document.querySelector('.averages-months').scrollIntoView({block:'start'})`);
  await field(first,'Justificativa das alterações','Conferência ficcional de onze competências');

  db('UPDATE esocial.calculation_profile_rules SET count_hours=false WHERE profile_id=1');
  await click(first,'Salvar revisão');
  await wait(first,`document.querySelector('main').innerText.includes('As regras financeiras mudaram')`);
  assert.equal(await first.evalPage(`document.querySelector('.averages-save textarea').value`),'Conferência ficcional de onze competências');
  await click(first,'Recalcular');
  await wait(first,`!${findButton('Salvar revisão')}.disabled`);
  await click(first,'Salvar revisão');
  await wait(first,`document.querySelector('main').innerText.includes('Revisão salva.')`);
  await wait(first,`document.querySelector('.averages-method').innerText.includes('Sem parcelas de horas aplicáveis')`);
  assert.equal(db(`SELECT version||':'||(calculation_basis->'selecao'->>'catalog_id')
    FROM esocial.payroll_average_revisions WHERE relationship_id=1`),'1:1');
  assert.equal(sourceFingerprint(),unchanged);
  await capture(first,directory,'consulta-revisao',`document.querySelector('.averages-method').scrollIntoView({block:'start'})`);
  await restart();
  await setup(first);
  await wait(first,`document.querySelector('main').innerText.includes('Configuração da revisão salva')`);
  assert.equal(await first.evalPage(`document.querySelector('select[aria-label="Decisão para 2025-06"]').value`),'excluir');

  await field(first,'Nome ou matrícula','Pessoa Fictícia');
  await click(first,'Buscar vínculos');
  const choices = '.averages-selection > .payroll-card:first-child';
  await wait(first,`document.querySelectorAll('${choices} .averages-link-list li').length===25`);
  await first.evalPage(`[...document.querySelectorAll('${choices} .averages-link-list button')].forEach(b=>b.click())`);
  await click(first,'Próxima',choices);
  await wait(first,`document.querySelector('${choices}').innerText.includes('Página 2') && document.querySelectorAll('${choices} .averages-link-list li').length===10`);
  await first.evalPage(`[...document.querySelectorAll('${choices} .averages-link-list button')].slice(0,5).forEach(b=>b.click())`);
  await click(first,'Consultar vínculos','.averages-page');
  await wait(first,`document.querySelectorAll('.averages-results tbody tr').length===31`);

  const account = await first.post('/administracao/usuarios',{action:'create',login:'conferencia.ficticia'});
  const code = secretFrom(account);
  assert.ok(code);
  assert.equal((await first.post('/administracao/empresas',{users:'conferencia.ficticia',company:1,role:'viewer',operation:'grant'})).status,200);
  assert.equal((await redeem(second,code,password)).url,'/entrar');
  assert.equal((await login(second,'conferencia.ficticia',password)).url,'/');
  await setup(second);
  await wait(second,`document.querySelector('main').innerText.includes('Esta conta não pode salvar revisões')`);
  assert.equal(await second.evalPage(`!!${findButton('Salvar revisão')}`),false);
  assert.equal((await second.call(PREVIEW,{janela:{...windowInput,empresa:2},vinculos:[{vinculo:3}]})).status,403);
  assert.equal((await second.call(SAVE,{})).status,403);
  console.log('E3.1 Chromium: alias, configuração compartilhada, vínculo, 13/12/11 competências, divisores, conflito, recálculo, preservação após reinício e escopo do leitor.');
}
