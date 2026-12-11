# FIX-001 — Plano aprovado de consolidação

O FIX-001 consolida as interfaces existentes da Plataforma Integrada. O proprietário aprovou como base a branch `identity-security-remediation` no commit `3ecde00933e37630a66054bf6acd665011eff01b`, com preservação de todas as alterações locais em `main`. O proprietário autorizou a Etapa 1 e, após revisar os dois adendos, autorizou a implementação completa da **Etapa 2**. O proprietário aceita a etapa depois de revisar a interface, a verificação e as capturas.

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
2. **Capacidades, empresa de trabalho e correção do Administrador.** Restaurar o acesso global do Administrador e distinguir autorização de existência de empresas. Acrescentar projeção central de ações e busca paginada por escopo. O adendo abaixo detalha a correção. Integrar `src/auth/`, `src/app_shell.rs`, `src/registry_http/`, seletores de cadastro, consulta e rubricas. Depende da moldura. Verificar zero, uma, várias e muitas empresas, perfil misto, revogação e URL adulterada. Retorno pela versão anterior da apresentação e da projeção de leitura.
3. **Fluxos administrativos e de conta.** Aplicar a estrutura comum a todas as ações, concentrar as atribuições em Acesso às empresas e preservar individual, lote e trilha. Arquivos de `src/auth/accounts/`. Depende da moldura e da autorização de tela e recurso. Verificar criação, recuperação, bloqueio, revogação, sessão recente, atribuições e auditoria. Retorno da apresentação com contas e trilha preservadas.
4. **Cadastro, consulta, rubricas e pendências.** Unificar formulários, estados, busca e contexto em `src/registry.rs`, `src/registry/import.rs`, `src/consultation_page.rs`, `src/rubric_page/` e `src/pending_page.rs`. Depende das capacidades e do contexto. Verificar retorno de filtros, rascunhos, XLSX, matrícula ausente, pendências e resultados financeiros. Retorno por tela.
5. **Importação, Histórico e Prévia.** Aplicar a apresentação de restrições, progresso e ações por trabalho em `src/ingest_page.rs`, `src/esocial.rs` e endpoints de leitura de `src/ingest_jobs/` quando necessários. Depende da projeção e do aceite do texto dos bloqueios. Verificar arquivo único e lote, filas, publicação, isolamento e recarga. Retorno da apresentação e leitura, preservando trabalhos, fontes e resultados.

## Validação planejada

| Sessão | Resultado esperado |
|---|---|
| Administrador global com cadastro vazio | Administração e módulos operacionais acessíveis. Empresas abre com lista vazia e permite criar a primeira empresa. Operações que exigem um registro exibem o estado vazio ou solicitam seleção quando houver registros. |
| Administrador global com empresas | Todas as permissões da aplicação e acesso às empresas atuais e futuras por concessão global, inclusive sem linhas em `auth.company_roles`. Atribuições existentes permanecem registradas. |
| Operador com uma empresa | Empresa preenchida onde obrigatória. Navegação e operações da empresa autorizada. |
| Operador com várias | Acesso às empresas autorizadas, troca de contexto e filtros que consertem o escopo ao navegar, recarregar e reiniciar. |
| Operador em A, Leitor em B | Edição em A, leitura em B e reavaliação após revogação. |
| Leitor | Cadastro, folha e histórico autorizados em leitura. |
| Conta sem atribuições | Visão geral, conta, ajuda e capacidades globais concedidas. |
| Visitante | Entrada, ativação e ajuda pública. Abertura de páginas protegidas leva ao login. |

Executar formatação, compilação nativa e WASM, build dos assets, unitários, regressões e os testes optativos em PostgreSQL descartável. Inspecionar formulários nativos e interativos no Chromium, menus, foco, teclado, estados e as três larguras. Em cada etapa, verificar estado no banco, recarga, reinício e os cenários concorrentes pertinentes. No escopo que alterar listas e processos, testar zero, um, vários e o limite documentado, incluindo mais de 100 resultados de busca, lotes de 50, planilha com 500 linhas em até 8 MiB, 60 competências e atribuição em lote de até 20 usuários. O aceite exige evidência observada e revisão do proprietário.

## Bloqueios conhecidos

- Na base inspecionada, a admissão persistente exige Manutenção, gerência de usuários e cobertura de envio sobre todo o cadastro. Com a correção da Etapa 2, a concessão de Administrador satisfará esses requisitos da aplicação. O processador continuará exigindo aprovação do proprietário do banco para o trabalho e o hash do arquivo.
- A opção de pasta cria um trabalho sem hash. A exigência de hash anterior ao processamento bloqueia a sequência. No ensaio, o upload e o envio da pasta permaneceram em fila com zero tentativas, e somente o upload tinha hash.
- Duas edições abertas do mesmo cadastro aceitam salvamentos sucessivos, com a segunda sobrescrevendo a primeira. Avisos de alterações locais protegem contra perda ao navegar. Controle de versão do registro e publicação ordinária são trabalhos separados.

## Adendo da Etapa 2 — Modelo do Administrador global

A Etapa 1 foi implementada em `4081c724e6de5514d6fa219b9281ac28b8d1a342`, na branch `fix-001-stage-1`, na cópia de trabalho `/home/dev/projects/platform-bootstrap-fix-001`. O proprietário definiu que o Administrador global possui todas as permissões da aplicação, com acesso a todas as empresas atuais e futuras por concessão global. O adendo atualiza a proposta da Etapa 2. O proprietário aprovou o plano revisado e autorizou sua implementação.

### Comportamento atual confirmado no código

- A 0011 concedeu ao Administrador os privilégios globais, com exceção de `legacy.maintenance`. A 0015 acrescentou as permissões empresariais. A 0017 retirou essas permissões, mantendo `companies.access` para descoberta de empresas e `users.manage` para administração de usuários.
- `Principal::scope` já deriva as empresas atuais de uma concessão global. Esse vetor é vazio em um banco sem empresas. A política de rotas interpreta o vetor vazio como acesso negado para Empresas e outras telas operacionais. O POST de empresas tem exceção para `companies.create`, mas sua tela e a busca continuam bloqueadas.
- A admissão de importações exige `users.manage`, `legacy.maintenance` e cobertura de `imports.submit`. Revise a mesma decisão no middleware e na transação. Confirme nos caminhos de histórico, recuperação e resolução a diferença entre ausência de concessão e ausência do registro solicitado.
- A navegação da Etapa 1 usa a decisão das rotas. O quadro de permissões efetivas já representa concessões globais empresariais como **Todas as empresas**. A falha da lista vazia também afeta os atalhos, e as capacidades de página e de recurso ainda precisam consumir a mesma política.

[0015](../../migrations/0015_administrator_company_permissions.sql) · [0017](../../migrations/0017_separate_administration_from_payroll.sql) · [Política de rotas](../../src/auth/policy.rs) · [Escopo](../../src/auth/mod.rs) · [Autorização transacional](../../src/auth/transaction.rs)

### Comportamento e interface propostos

- Após entrar com a conta inicial e concluir a ativação ou a troca obrigatória de senha quando aplicável, o Administrador abre **Cadastro → Empresas**, vê **Nenhuma empresa cadastrada** e seleciona **Nova empresa**. Após salvar, pode consultar e editar o registro imediatamente. Pode criar e acessar os registros seguintes pelo mesmo fluxo. Uma conta que só possua `companies.create` mantém a entrada de criação já aprovada na Etapa 2, com a listagem sujeita a `registry.read`.
- A sessão de Administrador oferece Trabalhadores e relação XLSX, Consulta e exportação de horas extras, Rubricas, Pendências, admissão e manutenção de importações, Prévia, Histórico, Administração e Auditoria. Ações com pré-requisitos exibem o estado correspondente, como **Selecione uma empresa**, lista vazia, fonte indisponível ou trabalho em espera de autorização. Exportação e resolução continuam exigindo os respectivos registros e filtros válidos.
- O seletor e as capacidades refletem a autorização efetiva. A troca de empresa atualiza os controles por operação. A tela de funções mostra **Todas as empresas** para as permissões aplicáveis ao Administrador global. Atribuições individuais continuam administráveis para Operadores e Leitores, inclusive uma pessoa com papéis diferentes em empresas distintas.
- A admissão continua usando a fila e os estados atuais. A publicação conserva a verificação do trabalho, do hash e da aprovação do proprietário do banco. Os logins PostgreSQL `platform_app`, `platform_worker` e `platform_owner` mantêm suas responsabilidades e privilégios. Preservar validação da sessão, CSRF, ordem dos bloqueios, auditoria, regras de propriedade de trabalhos não publicados e validação de empresas identificadas nos trabalhos existentes.

### Etapas técnicas, arquivos e retorno

1. Acrescentar `migrations/0018_restore_administrator_permissions.sql`, se 0018 continuar disponível, com concessão idempotente ao papel existente para cada entrada de `auth.permissions`, inclusive `legacy.maintenance`. Preservar 0011–0017, os vínculos e os privilégios PostgreSQL. Documentar a concessão ao adicionar novas permissões em migrações futuras.
2. Em `src/auth/{mod,policy,transaction}.rs`, reutilizar a resolução de permissões com sessão válida para distinguir a concessão global empresarial do conjunto de IDs materializado. A entrada na rota aceita a autorização global mesmo com zero IDs. Operações sobre registros ainda exigem o alvo existente dentro do escopo, e operações globais continuam exigindo sua concessão específica. Para manutenção, reconhecer a cobertura global diretamente e manter a verificação explícita de cobertura para os demais casos com concessão delegada. Revalidar sob os guardas existentes antes das escritas.
3. Integrar a projeção prevista na Etapa 2 em `src/app_shell.rs`, `src/app.rs`, `src/registry.rs`, `src/registry_http.rs` e `src/registry_http/repository.rs`. Reutilizar os seletores, estados de página e endpoints existentes. Ajustar consumidores de capacidades em Consulta, Rubricas, Pendências e Importações, inclusive `src/ingest_jobs/{http,repository}.rs` e `src/pending_http.rs` apenas onde a ausência de IDs bloquear uma operação global. Ajustar `src/auth/accounts/admin_access.rs` para a apresentação do alcance efetivo onde necessário.
4. Atualizar `docs/admin-console.md` na implementação. Ampliar `scripts/test-auth-browser.mjs` e os testes descartáveis de autorização, bootstrap, cadastro e ingestão. O relatório da Etapa 2 deve listar arquivos, migração, resultados observados e capturas, além de branch, commit, worktree, espaço, processos, temporários e limpeza conforme `AGENTS.md`.

A mudança depende da moldura da Etapa 1 e da aplicação da nova migração pelo proprietário do banco. O risco principal é ampliar a cobertura de um controle de recurso ao corrigir a entrada em telas. Verificar o comportamento de alvo ausente e forjado, a revogação concorrente e a publicação com aprovação. Para retorno, tratar a reversão da interface e a reversão da política como operações coordenadas. Restaurar um binário anterior deixa os dados da migração em vigor. Restaurar a política anterior, se aprovado, exige uma migração compensatória revisada, preservando sessões, vínculos, auditoria e fila.

### Validação adicional

| Cenário | Resultado esperado | Evidência prevista |
|---|---|---|
| Banco novo com apenas a conta inicial | A conta realiza o fluxo de entrada. Cadastro vazio retorna lista vazia autorizada, com **Nova empresa** disponível. Todos os módulos existentes abrem com seus estados iniciais. | Chromium autenticado e respostas das buscas e opções de empresa. Confirmar zero empresas e zero atribuições individuais do Administrador antes do primeiro cadastro. |
| Primeira empresa, empresas seguintes e sessão já aberta | O Administrador cria, consulta e edita o primeiro e os próximos cadastros sem atribuir permissões a si. Uma empresa criada em outra sessão aparece após recarga. | Formulários reais, pesquisa e alternância de empresa no Chromium. Confirmar registros, trilha, permissões efetivas e ausência de novas linhas de atribuição individual para a conta. |
| Acesso funcional do Administrador | Cadastro e vínculos, consulta, XLSX, rubricas, pendências, admissão, recuperação autorizada, console, usuários e auditoria funcionam com artefatos fictícios e pré-requisitos válidos. | Exercitar leitura e escrita conforme a operação. Conferir filtros, valores do XLSX, alterações persistidas e auditoria. Verificar estado vazio nas telas em que faltar o alvo. |
| Papéis empresariais | Operador em A mantém a escrita e leitura autorizadas em A. Leitor em B mantém leitura em B. Perfil misto muda por empresa. Contas sem vínculo não acessam empresas por URL ou API. | Chromium e chamadas diretas. Conferir controles, alvos forjados, recusa de escrita de Leitor, revogação e ausência de efeitos no banco. |
| Atualização a partir de 0017 | A migração restaura todas as permissões do Administrador, preservando atribuições existentes e as permissões de Operador e Leitor. | Atualizar uma segunda base fictícia em 0017. Comparar `auth.role_permissions`, `auth.company_roles`, contas, trilha e privilégios PostgreSQL antes e depois. |
| Fronteira do processador | Trabalho sem aprovação do proprietário permanece em espera. O Administrador da aplicação mantém acesso ao fluxo aplicável, com publicação reservada ao processador e à aprovação vigente. | Conferir tentativas, publicação e privilégios no PostgreSQL descartável. Exercitar um trabalho aprovado e outro em espera, além da recusa de aprovação pelo login web. |

A execução inclui formatação, compilação nativa e WASM, regressões e capturas Chromium a 1920×1080, 1366×768 e 390×844. Registrar separadamente os testes técnicos e o aceite do proprietário. A inspeção inicial deste adendo foi estática. Consulte o relatório da etapa para verificar os resultados da execução.

### Criação de contas independente do cadastro

**Causa confirmada no código.** O formulário **Criar conta** combina o perfil global com opções de Operador e Leitor e um seletor de empresa. A opção padrão já permite criar uma conta sem atribuição. Se o formulário pede Operador ou Leitor, a transação exige uma empresa e insere o vínculo junto com a conta. Isso mistura a criação da identidade com a atribuição de acesso e apresenta opções que dependem de um cadastro preenchido.

**Fluxo proposto.** Em **Administração → Usuários → Criar conta**, escolher entre **Conta padrão** e **Administrador**. A primeira é a opção inicial. A criação é concluída mesmo com zero empresas. A página entrega o código de ativação conforme o fluxo vigente. Uma conta padrão ativada tem acesso à conta, à ajuda e à visão geral sem escopo empresarial. O perfil global Administrador herda a política do adendo anterior. Para uma conta padrão, abrir **Acesso às empresas**, selecionar a primeira empresa e conceder Operador. Repetir para a segunda empresa com Leitor. O mesmo usuário terá as duas atribuições e os controles de cada operação serão resolvidos pela empresa de trabalho.

**Estados e fronteiras.** O formulário de criação exibe carregamento da operação, sucesso com o código, e os erros existentes de entrada, conflito, sessão, permissão e indisponibilidade. O seletor de empresa e os papéis empresariais saem desse formulário. A ficha de usuário mantém a consulta às atribuições e usa o atalho para **Acesso às empresas** para alterações. Nessa tela, preservar seleção de empresas cadastradas, leitura da lista, atribuição individual e em lote, reenvio idempotente e recusa de empresa inexistente. Uma conta padrão sem vínculo recebe um estado explícito na operação. A estrutura do restante do console segue para a Etapa 3.

**Implementação e retorno.** Em `src/auth/accounts/pages.rs`, simplificar o formulário e apontar a ficha ao fluxo existente. Em `src/auth/accounts/administration.rs`, limitar a criação a conta padrão ou Administrador, rejeitar dados de atribuição empresarial enviados à criação e centralizar as alterações empresariais na operação vigente de `/administracao/empresas`. Verificar os consumidores dos comandos antigos de atribuição na ficha antes de desativá-los. Reutilizar a emissão de código, os guardas de sessão recente, CSRF, a transação, as chaves estrangeiras e a auditoria. A criação independente dispensa migração. A migração de permissões continua prevista no adendo anterior. O retorno da interface mantém contas, códigos, atribuições e auditoria. Atualizar `docs/admin-console.md`, `scripts/test-auth-browser.mjs`, os testes de bootstrap, autorização e cadastro pertinentes e o relatório da Etapa 2.

### Evidência de diagnóstico e versão instalada

A inspeção local encontrou as unidades do web e do worker instaladas, ambas inativas. O arquivo `/opt/platform/platform-web` era idêntico ao binário release no worktree FIX-001, com SHA-256 `21684a3028a23dfb4912f01ed15f3defb48bb3f83cee3aae8ac82fe7e70e8a25`. Rodado isoladamente com PostgreSQL 17 descartável, o artefato aplicou migrações até 0017. O checkout da Etapa 1 também termina nessa migração. O estado do banco ativo e a identificação da migração relatada pelo proprietário não foram verificados.

| Sondagem com a conta inicial | Observação |
|---|---|
| Bootstrap com zero empresas e zero atribuições | Login e troca obrigatória de senha passaram. Administração respondeu 200 e Empresas respondeu 403. |
| Restauração simulada de 16 de 16 concessões, ainda com zero empresas | Empresas, busca cadastral e Consulta responderam 403. A simulação alterou exclusivamente as concessões no banco descartável. |
| Criação da primeira empresa pela API | O POST respondeu 200. PostgreSQL registrou uma empresa e zero atribuições. Empresas, busca e Consulta passaram a responder 200. |

O resultado identifica duas causas independentes no artefato examinado: o perfil da 0017 e o uso do conjunto materializado de empresas como condição de entrada. Uma migração pode corrigir as concessões no banco enquanto o binário antigo ainda recusa a navegação com o cadastro vazio. A aplicação e o PostgreSQL da sondagem foram encerrados. O diretório descartável foi removido. A sondagem HTTP confirma a falha de base. O aceite completo continua pendente.

### Sequência de aceite da criação de contas

| Passo | Resultado esperado e evidência a registrar |
|---|---|
| 1 e 2. Bootstrap e cadastro vazio | Fazer login e concluir o fluxo inicial em Chromium. Abrir **Empresas** e confirmar lista vazia, **Nova empresa** disponível e zero atribuições para o Administrador. |
| 3 e 4. Criação e ativação sem empresa | Criar conta padrão enquanto o cadastro está vazio. Ativar em outro contexto do Chromium. Conferir o estado inicial da interface, a recusa em áreas protegidas e zero registros em `auth.company_roles` para a nova conta. Confirmar que um pedido de criação com atribuição empresarial é recusado sem criar conta ou vínculo. |
| 5. Primeira e segunda empresas | Criá-las pelo formulário existente. Verificar inscrições e registros persistidos, busca das duas empresas e contagem de zero atribuições individuais para o Administrador. |
| 6. Papéis distintos | Usar **Acesso às empresas** para conceder Operador na primeira e Leitor na segunda. Confirmar as duas linhas e a trilha. Repetir uma concessão e tentar um ID inexistente, verificando número de vínculos, auditoria e resposta. |
| 7 e 8. Empresa e papel efetivos | Recarregar a sessão da conta padrão. Ler ambas as empresas, executar uma escrita autorizada na primeira e verificar recusa e ausência de gravação na segunda. Conferir que a sessão de Administrador continua apta às duas operações, sem atribuições próprias. |
| 9. Reinício | Encerrar e reiniciar apenas o web descartável com o mesmo banco e o mesmo par de binário e assets. Reabrir as duas sessões e conferir navegação, papéis, registros e contagens. |
| Atualização desde 0017 | Preparar uma segunda base com o artefato anterior. Aplicar a migração aditiva com o proprietário descartável e repetir a sequência em cadastro vazio. Revalidar em cenário populado a preservação de contas, atribuições e auditoria existentes. |

Registrar capturas antes e depois da criação em 1920×1080, 1366×768 e 390×844. Registrar os commits e hashes do binário e dos assets testados, o conjunto efetivo de permissões e os resultados funcionais. As instruções de implantação no relatório devem registrar a compilação de release do commit testado com `PLATFORM_BUILD_ID` identificando a revisão, a execução de `target/release/platform-web --migrate` com `DATABASE_URL` da conta proprietária obtida pelo prompt documentado, e a publicação coordenada do binário e de `target/site`. Em implantação autorizada à parte, conferir o identificador em **Saúde do sistema** e a autorização em uso após o reinício. O aceite deste trabalho usa exclusivamente instâncias descartáveis.

### Autorização da Etapa 2

Os dois adendos foram aprovados. A autorização inclui Administrador global, projeção de capacidades, contexto multiempresa e criação independente de contas e empresas, em qualquer ordem. O aceite utiliza Chromium autenticado e bases descartáveis nova e atualizada a partir de 0017. O banco ativo e os serviços instalados exigem autorização separada. Após a Etapa 2, aguardar o aceite do proprietário.
