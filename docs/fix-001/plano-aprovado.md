# FIX-001 — Plano aprovado de consolidação

O FIX-001 consolida as interfaces existentes da Plataforma Integrada. O proprietário aprovou como base a branch `identity-security-remediation` no commit `3ecde00933e37630a66054bf6acd665011eff01b`, com preservação de todas as alterações locais em `main`. A autorização de implementação cobre **somente a Etapa 1**. O proprietário aceita a etapa depois de revisar a interface, a verificação e as capturas.

## Estado avaliado

`main`, no commit `2b9e3d145f44de8de1c31944247c046b41c0b7fe`, tinha uma página administrativa informativa, acesso local e dez migrações. A base aprovada tem login, conta, console administrativo, PostgreSQL com as migrações 0001–0017 e autorização por empresa. O plano se aplica a essa base.

As sete modificações de `main` estavam em `README.md`, `crates/module-esocial/src/consultation/calculate.rs`, `src/consultation_http.rs`, `src/consultation_http/workbook_check.rs`, `src/consultation_http/workbook_check/workbook_summary.rs`, `src/consultation_page.rs` e `src/lib.rs`. Os arquivos locais fora do índice eram `docs/esocial-reference-audit.md`, `src/consultation_http/presentation.rs`, `src/consultation_http/workbook_check/source_audit.rs` e `src/consultation_view.rs`.

A inspeção usou Chromium a 1920×1080, 1366×768 e 390×844, com duas bases PostgreSQL descartáveis. Na versão autenticada, o navegador reproduziu a troca de moldura em Administração e Conta, atalhos que dirigiam para páginas negadas pelo servidor, ações de escrita visíveis a Leitores e excesso de navegação vertical a 390×844. O pacote local de `main` permitiu inspecionar o HTML renderizado, com hidratação incompleta. A suíte de aceite ficou reservada à implementação.

| Área | URLs existentes |
|---|---|
| Entrada e conta | `/entrar`, `/ativar-conta`, `/conta/senha`, `/conta/sessoes`, `/ajuda`, `POST /sair` |
| Plataforma e cadastro | `/`, `/empresas`, `/departamento-pessoal/trabalhadores`, `/departamento-pessoal/importar-trabalhadores` |
| eSocial | `/esocial/horas-extras/consulta`, `/esocial/importacoes`, `/esocial/pendencias`, `/esocial/rubricas`, `/esocial/importar`, `/esocial/previa`, `/esocial/rubricas/modelo.csv` |
| Administração | `/administracao` e as seções `usuarios`, `funcoes`, `empresas`, `sessoes`, `processamentos`, `auditoria`, `seguranca`, `saude`, `configuracoes`, `diagnostico` e `ajuda` |

As telas operacionais usavam o shell Leptos de `src/app.rs` e `style/main.css`. As telas de identidade e Administração montavam documentos separados no Axum com `style/auth.css`. O cadastro compartilhado fica em `core`, os dados de trabalho e de folha em `esocial`, a fila em `jobs`, e identidade e auditoria em `auth` e `audit`. Essas estruturas suportam a consolidação sem alterações de esquema. [Arquitetura](../architecture.md) · [Console existente](../admin-console.md)

## Layout, navegação e contexto

```text
┌──────────────────────┬──────────────────────────────────────────────────┐
│ Plataforma Integrada │ Departamento Pessoal › eSocial › Consulta        │
│ Visão geral          │ Empresa de trabalho [Empresa ▾]   Ajuda   Conta  │
│ Cadastro             ├──────────────────────────────────────────────────┤
│   Empresas           │ Consultar   Histórico   Pendências   Rubricas    │
│ Departamento Pessoal├──────────────────────────────────────────────────┤
│   Trabalhadores      │ Consulta de horas extras                          │
│   eSocial            │ Período, filtros e ação principal                │
│ Administração        │ Resumo, resultados e ações autorizadas           │
└──────────────────────┴──────────────────────────────────────────────────┘
```

Em tela estreita, **Menu**, identidade da plataforma e **Minha conta** ficam na barra superior. A trilha, o contexto e a navegação da área ficam acima do conteúdo. Tabelas largas rolam dentro de sua própria região.

A visão geral mostra os atalhos executáveis. O eSocial oferece, na ordem, Consultar, Histórico, Pendências, Rubricas e Importar eventos conforme acesso. Quando Consultar é inacessível, a entrada é a primeira seção autorizada. A prévia permanece na área restrita. Administração agrupa Pessoas e acessos, Operação e Auditoria e segurança. Minha conta reúne alteração de senha, sessões e saída. Login e ativação usam a identidade visual comum e oferecem ajuda pertinente.

A empresa de trabalho é um contexto validado por operação. Para zero empresas, a tela deve apresentar o estado e preservar as áreas globais acessíveis. Com uma empresa, deve pré-selecioná-la onde obrigatória. Com várias, permite trocar. Para listas grandes, usa busca paginada por nome ou inscrição. `?empresa=` preserva o contexto nas telas relacionadas, após recarga e reinício. A troca reconhece alterações locais pendentes e descarta resultados dependentes da empresa anterior. Ações e links usam capacidades vindas da autorização efetiva do servidor. Sessão, CSRF, escopo e validação transacional continuam sob responsabilidade do backend.

O proprietário também aprovou criar empresa com `companies.create` mesmo sem acesso à folha, concentrar as alterações de atribuições em Acesso às empresas e explicitar os bloqueios de importação e edição concorrente. Esses itens seguem as respectivas etapas de implementação.

## Fluxos e componentes

| Tela | Fluxo anterior | Fluxo aprovado |
|---|---|---|
| Entrada e conta | Páginas com navegação própria para entrar, ativar, recuperar senha e manter sessões. | Formulários de entrada e ativação com marca e ajuda. Alterar senha, Minhas sessões e Sair no menu da sessão. |
| Visão geral | Indicadores e atalhos operacionais fixos. | Indicadores no escopo atual e atalhos autorizados. |
| Empresas | Buscar e editar no mesmo painel, com o cadastro de nova empresa aberto de início. | Buscar, abrir detalhes e editar ou criar conforme a capacidade. Preservar empregador, estabelecimento e ligação com Trabalhadores. |
| Trabalhadores e Relação XLSX | Filtrar e abrir vínculo ou cadastrar pessoa. Abrir rota própria para revisar e confirmar XLSX. | Herdar o contexto e mostrar ações pela capacidade. Preservar revisão, cancelamento, confirmação e vínculo sem matrícula. |
| Importar eventos e Prévia | Selecionar origem, enviar lote e acompanhar. A prévia calcula uma matrícula e competência. | Informar o acesso restrito e a situação da pasta. Distinguir fila, autorização e publicação. Preservar a prévia temporária. |
| Histórico | Acompanhar lotes, abrir resultado e ações condicionais. | Estado legível, ações autorizadas por trabalho, paginação sem perder o agrupamento e ligações ao resultado publicado. |
| Consulta | Selecionar empresa, competências, catálogo e perfil. Consultar detalhes e exportar. | Herdar empresa, escolher período explicitamente, ler cobertura e exportar apenas quando autorizado. |
| Rubricas | Abrir pela consulta, navegar entre catálogos, rubricas, perfis e associações. | Entrada no módulo, retorno com contexto e aviso de alterações locais. Preservar vigências, importações e exceções. |
| Pendências | Paginar, revisar a origem e associar ao vínculo elegível. | Manter a ligação e o contexto autorizado no fluxo de revisão e mostrar o resultado persistido. |
| Administração | Console separado, com seções próprias e atribuição de empresas em dois pontos. | Mesmo shell. Usuários concentra ações de conta, funções globais e ligação à edição em Acesso às empresas. Sessões, Processamentos, Auditoria, Segurança, Saúde, Configurações, Diagnóstico e Ajuda preservam suas finalidades. |

Reaproveitar a moldura existente, navegação nativa, cartões, campos, formulários, mensagens e paginação. Compartilhar foco, hierarquia de botões, cabeçalhos e apresentação de tabelas. Cada tela deve tratar carregamento, vazio, sucesso, erro, serviço indisponível, permissão restrita, somente leitura e alterações locais. Manter os textos da interface em português brasileiro.

## Etapas

1. **Moldura e entrada — autorizada.** Unificar a apresentação em um componente Leptos reutilizado nas páginas operacionais e nas respostas nativas de conta e Administração. Integrar menu, trilha, marca, ajuda, conta e estilos. Arquivos esperados em `src/app.rs`, novo `src/app_shell.rs`, `src/main.rs` quando necessário, `src/auth/accounts/` e `style/`. Reusar formulários, rotas, sessão e CSRF do Axum. Verificar Chrome com SSR/WASM, todas as rotas, ações de entrada e conta, navegação por teclado e as três resoluções. O risco principal é divergência de hidratação ou de assets. Retorno pelo par anterior de binário e frontend.
2. **Capacidades e empresa de trabalho.** Acrescentar projeção central de ações e busca paginada por escopo. Integrar `src/auth/`, `src/app_shell.rs`, `src/registry_http/`, seletores de cadastro, consulta e rubricas. Depende da moldura. Verificar zero, uma, várias e muitas empresas, perfil misto, revogação e URL adulterada. Retorno pela versão anterior da apresentação e da projeção de leitura.
3. **Fluxos administrativos e de conta.** Aplicar a estrutura comum a todas as ações, concentrar as atribuições em Acesso às empresas e preservar individual, lote e trilha. Arquivos de `src/auth/accounts/`. Depende da moldura e da autorização de tela e recurso. Verificar criação, recuperação, bloqueio, revogação, sessão recente, atribuições e auditoria. Retorno da apresentação com contas e trilha preservadas.
4. **Cadastro, consulta, rubricas e pendências.** Unificar formulários, estados, busca e contexto em `src/registry.rs`, `src/registry/import.rs`, `src/consultation_page.rs`, `src/rubric_page/` e `src/pending_page.rs`. Depende das capacidades e do contexto. Verificar retorno de filtros, rascunhos, XLSX, matrícula ausente, pendências e resultados financeiros. Retorno por tela.
5. **Importação, Histórico e Prévia.** Aplicar a apresentação de restrições, progresso e ações por trabalho em `src/ingest_page.rs`, `src/esocial.rs` e endpoints de leitura de `src/ingest_jobs/` quando necessários. Depende da projeção e do aceite do texto dos bloqueios. Verificar arquivo único e lote, filas, publicação, isolamento e recarga. Retorno da apresentação e leitura, preservando trabalhos, fontes e resultados.

## Validação planejada

| Sessão | Resultado esperado |
|---|---|
| Administrador sem folha | Administração, conta, ajuda e capacidades globais concedidas. Controle da empresa depende de autorização específica. |
| Administrador com atribuições | Funções administrativas e operações autorizadas nas respectivas empresas. Manutenção depende da política vigente. |
| Operador com uma empresa | Empresa preenchida onde obrigatória. Navegação e operações da empresa autorizada. |
| Operador com várias | Acesso às empresas autorizadas, troca de contexto e filtros que consertem o escopo ao navegar, recarregar e reiniciar. |
| Operador em A, Leitor em B | Edição em A, leitura em B e reavaliação após revogação. |
| Leitor | Cadastro, folha e histórico autorizados em leitura. |
| Conta sem atribuições | Visão geral, conta, ajuda e capacidades globais concedidas. |
| Visitante | Entrada, ativação e ajuda pública. Abertura de páginas protegidas leva ao login. |

Executar formatação, compilação nativa e WASM, build dos assets, unitários, regressões e os testes optativos em PostgreSQL descartável. Inspecionar formulários nativos e interativos no Chromium, menus, foco, teclado, estados e as três larguras. Em cada etapa, verificar estado no banco, recarga, reinício e os cenários concorrentes pertinentes. No escopo que alterar listas e processos, testar zero, um, vários e o limite documentado, incluindo mais de 100 resultados de busca, lotes de 50, planilha com 500 linhas em até 8 MiB, 60 competências e atribuição em lote de até 20 usuários. O aceite exige evidência observada e revisão do proprietário.

## Bloqueios conhecidos

- Importações persistentes exigem Manutenção, gerência de usuários e cobertura de envio sobre todo o cadastro. O processador exige aprovação do proprietário do banco para o trabalho e o hash do arquivo.
- A opção de pasta cria um trabalho sem hash. A exigência de hash anterior ao processamento bloqueia a sequência. No ensaio, o upload e o envio da pasta permaneceram em fila com zero tentativas, e somente o upload tinha hash.
- Duas edições abertas do mesmo cadastro aceitam salvamentos sucessivos, com a segunda sobrescrevendo a primeira. Avisos de alterações locais protegem contra perda ao navegar. Controle de versão do registro e publicação ordinária são trabalhos separados.

O limite de execução atual é a Etapa 1. As Etapas 2–5 aguardam autorização própria depois do aceite.
