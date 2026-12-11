# FIX-001 — Relatório da Etapa 2

A Etapa 2 reúne a autorização efetiva, o contexto multiempresa, o acesso global do Administrador e a criação independente de contas. A implementação usa o worktree existente `/home/dev/projects/platform-bootstrap-fix-001`, branch `fix-001-stage-1`, com base `4081c724e6de5514d6fa219b9281ac28b8d1a342`. [Plano e autorizações](plano-aprovado.md)

## Causas e correções

- **Administrador global.** A migração 0015 concedia permissões empresariais ao Administrador. A 0017 retirou essas concessões e preservou a descoberta das empresas. A migração aditiva 0018 concede todas as permissões existentes da aplicação, inclusive manutenção. O escopo global continua sendo calculado sobre as empresas atuais, incluindo as cadastradas depois do login.
- **Cadastro vazio.** A política de entrada confundia zero IDs com ausência de concessão. A resolução agora identifica a concessão global e o escopo atribuído antes de materializar os registros. As operações sobre registros continuam verificando o alvo. Os guardas originais revalidam as permissões das escritas e as aprovações do processador continuam vinculadas ao trabalho e aos bytes autorizados.
- **Onboarding.** O formulário de Usuários combinava a criação de contas com a concessão de Operador e Leitor. A criação oferece **Conta padrão** ou **Administrador**. O servidor rejeita tentativas de embutir uma atribuição empresarial nessa operação. A tela de Usuários direciona as alterações de empresa à seção existente **Acesso às empresas**.
- **Empresa de trabalho.** Busca paginada de 25 empresas por nome ou inscrição, com o filtro autorizado da operação, no seletor compartilhado. O contexto via `?empresa=` acompanha os links pertinentes. As telas usam a projeção do servidor para apresentar as ações e a API mantém a autorização por recurso e sessão.

## Fluxo anterior e novo

| Tarefa | Antes | Agora |
|---|---|---|
| Abrir o primeiro cadastro | A API podia criar uma empresa, mas a rota e a busca retornavam 403 enquanto o escopo materializado estivesse vazio. | Entrar como Administrador, abrir **Cadastro → Empresas**, escolher **Nova empresa**, preencher identificação e salvar. A empresa passa a estar acessível sem atribuição individual. |
| Criar e ativar conta | **Criar conta** mostrava empresa e perfis empresariais junto do perfil global. | Abrir **Administração → Usuários**, criar uma conta padrão ou global e utilizar o código de ativação. Empresa e conta podem ser criadas em qualquer ordem. |
| Conceder permissões | A ficha de usuário oferecia um segundo formulário de atribuição. | Abrir **Acesso às empresas**, selecionar a empresa, informar o usuário e o perfil, confirmar e repetir para outra empresa quando necessário. |
| Trabalhar em outra empresa | Empresas, Trabalhadores, Consulta e Rubricas mantinham seleções independentes. | Abrir **Empresa de trabalho**, pesquisar, selecionar ou voltar ao conjunto autorizado onde disponível. Os destinos pertinentes carregam o contexto e recalculam as ações. A Consulta pré-seleciona uma única empresa elegível. |

## Estrutura e componentes

A moldura `AppFrame` da Etapa 1 continua compartilhada pelas telas Leptos e pelos formulários nativos. O seletor de empresa entra entre a trilha e a navegação do módulo nas telas de Empresas, Trabalhadores, Consulta, Rubricas e Pendências. A listagem e o detalhe usam a mesma busca autorizada. A Administração conserva o formulário nativo, a navegação existente e as ações protegidas por sessão recente. A Etapa 2 remove os campos de empresa e de função empresarial da criação da conta e o formulário duplicado de atribuição da ficha de usuário. Conserva os comandos antigos protegidos do servidor, ainda exercitados pela regressão.

Ao revisar os trechos extensos de Trabalhadores e do console, as mudanças de autorização ficaram nos pontos de consulta e de habilitação dos controles. A edição, a validação dos campos e o HTML nativo permanecem nos componentes existentes.

## Arquivos

| Arquivo | Finalidade |
|---|---|
| `migrations/0018_restore_administrator_permissions.sql` | Concessão idempotente de todas as permissões existentes ao papel global. |
| `src/auth/mod.rs`, `src/auth/policy.rs`, `src/auth/transaction.rs` | Resolução do escopo e distinção entre concessão e IDs, com as verificações de sessão e manutenção existentes. |
| `src/auth/accounts/administration.rs`, `src/auth/accounts/pages.rs` | Criação independente, rejeição de parâmetros empresariais no cadastro de conta e navegação para atribuição. |
| `src/working_company.rs`, `src/lib.rs` | Tipos e seletor compartilhados de empresa, acesso e ações. |
| `src/app.rs`, `src/app_shell.rs`, `style/main.css` | Integração do contexto na moldura e navegação responsiva. |
| `src/registry_http.rs`, `src/registry_http/repository.rs`, `src/registry.rs` | Endpoint paginado, detalhe e controles de Empresas e Trabalhadores. |
| `src/consultation_page.rs`, `src/rubric_page.rs` | Consumo do contexto e controle de exportação e links. |
| `src/pending_http.rs`, `src/pending_page.rs` | Filtro de Pendências por empresa autorizada. |
| `src/ingest_jobs/http.rs`, `src/ingest_jobs/repository.rs`, `src/ingest_page.rs` | Distinção entre concessão e conjunto de IDs nas ações de importação e projeção de controles de manutenção. |
| `scripts/test-auth-browser.mjs`, `scripts/test-stage2-onboarding.mjs` | Cobertura Chromium, PostgreSQL descartável, ordens de criação, perfis mistos e reinício. |
| `docs/admin-console.md`, `docs/fix-001/plano-aprovado.md`, `docs/fix-001/etapa-2.md` | Fluxo e política atualizados, autorização da etapa e relatório. |

Os arquivos novos são a migração 0018, o módulo `src/working_company.rs`, o roteiro `scripts/test-stage2-onboarding.mjs`, este relatório e as imagens originais listadas na seção de evidência. Os demais arquivos da tabela foram modificados. Nenhum arquivo foi removido ou renomeado.

## Migração, publicação autorizada e retorno

A migração 0018 insere concessões em `auth.role_permissions`. Aplicar com `platform_owner` pelo prompt documentado. As migrações 0001–0017, as credenciais e os privilégios PostgreSQL existentes permanecem no histórico da base.

A partir do commit escolhido para a publicação, gere e identifique o par de binário e assets:

```bash
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
PLATFORM_BUILD_ID="$(git rev-parse HEAD)" LEPTOS_OUTPUT_NAME=platform-web cargo leptos build --release --cargo-frozen
sha256sum target/release/platform-web target/site/pkg/platform-web.{css,js,wasm}
```

Somente em uma janela autorizada, preserve o par anterior e confirme o endpoint, a base e o papel proprietário da migração. O servidor web e o processador mantêm credenciais próprias. Execute os comandos abaixo a partir do worktree aprovado.

```bash
FIX001_ROLLBACK="/opt/platform-fix001-backup-$(date +%Y%m%d-%H%M%S)"
sudo install -d -m 0700 "$FIX001_ROLLBACK"
sudo cp -a /opt/platform/platform-web /opt/platform/site "$FIX001_ROLLBACK/"
sudo sha256sum "$FIX001_ROLLBACK/platform-web" "$FIX001_ROLLBACK/site/pkg/platform-web."{css,js,wasm}
read -rsp 'Owner DATABASE_URL: ' FIX001_OWNER_URL
printf '\n'
DATABASE_URL="$FIX001_OWNER_URL" target/release/platform-web --migrate
unset FIX001_OWNER_URL
sudo bash deploy/install-app.sh
```

Após a publicação autorizada, compare o hash de `/opt/platform/platform-web` e dos três assets publicados com o par aprovado. Confira **Administração → Saúde do sistema → Identificador da compilação**, as migrações aplicadas e a autorização efetiva de um Administrador. Teste o cadastro vazio em uma base descartável antes de usar a publicação.

Para retornar em uma janela autorizada, confirme os hashes do backup e restaure o par anterior. Preserve também os assets da Etapa 2 para diagnóstico. Use o valor de `FIX001_ROLLBACK` registrado na publicação.

```bash
sudo test -x "$FIX001_ROLLBACK/platform-web"
sudo test -d "$FIX001_ROLLBACK/site/pkg"
sudo systemctl stop platform-web platform-worker
sudo install -m 0755 "$FIX001_ROLLBACK/platform-web" /opt/platform/platform-web
sudo mv /opt/platform/site "$FIX001_ROLLBACK/site-etapa-2"
sudo cp -a "$FIX001_ROLLBACK/site" /opt/platform/site
sudo systemctl start platform-web platform-worker
sudo sha256sum /opt/platform/platform-web /opt/platform/site/pkg/platform-web.{css,js,wasm}
```

O retorno de binário mantém as concessões da 0018. Se a política também precisar ser revertida, use uma migração compensatória revisada e autorizada, preservando contas, atribuições, sessões, auditoria e trabalhos. A versão anterior volta a exigir IDs materializados para a entrada nas telas afetadas. Verifique login, autorização e saúde após o retorno.

## Desvios e limitação de escopo

A projeção usa um endpoint compartilhado com paginação no PostgreSQL para manter a busca na fronteira de autorização já usada pelo cadastro. A apresentação de permissões efetivas da Administração já distinguia o escopo global e foi reutilizada. A verificação transacional da manutenção manteve a consulta explícita de cobertura junto da concessão. No primeiro build de release, o compilador excedeu o limite de tipos ao compor a moldura. O seletor agora é convertido em `AnyView` no ponto de composição, preservando a estrutura renderizada.

## Limites

A consolidação ampla do console segue para a Etapa 3. A publicação ordinária, a origem por pasta de servidor e a sobrescrita concorrente conservam os bloqueios documentados no plano. O aviso de processador offline nas capturas corresponde ao web descartável sem processador em segundo plano. A mensagem em inglês sobre o login dedicado sai no log do processo, enquanto o navegador apresenta a situação operacional em português. O contexto de trabalho segue na URL, e cada destino aplica as próprias permissões. A consulta de horas extras conserva o cálculo, os filtros e o contrato de exportação da base aprovada. A projeção e o contexto são atualizados ao navegar, recarregar ou buscar. A apresentação de trabalhadores e vínculos conserva os demais formulários da etapa anterior. As escritas continuam sujeitas à revalidação transacional após revogação. A aplicação instalada e seu banco ativo estão fora desta publicação.

## Matriz de validação

| Cenário | Resultado esperado | Observado e evidência | Estado |
|---|---|---|---|
| Visitante | Redirecionamento do cadastro para Entrada, sem navegação autenticada. | Contexto Chromium sem cookies redirecionado a `/entrar`. A regressão confirmou ausência dos menus protegidos, além de Entrada, Ativação e Ajuda. | Passou |
| Administrador com banco vazio | Bootstrap, acesso ao cadastro vazio e abertura de todos os módulos. | Ativação e login em formulários reais, zero empresas e zero atribuições. As 21 rotas operacionais e administrativas da matriz retornaram a tela autorizada. | Passou |
| Conta padrão sem empresa | Criar, ativar, entrar e usar Minha conta com acesso empresarial restrito. | O formulário de criação oferece Conta padrão e Administrador. Ativação e entrada pelo Chromium. Zero linhas em `auth.company_roles`. Empresas e Administração retornaram 403. Minhas sessões abriu. | Passou |
| Dependências do onboarding | Criar conta e empresa em qualquer ordem. | Base nova exercitou conta antes das empresas. Base atualizada desde 0017 exercitou empresas antes da conta. As duas empresas foram criadas pelos formulários reais. | Passou |
| Administrador sem atribuições e com cadastro preenchido | Visualizar e editar empresas atuais e futuras por perfil global. | O Administrador abriu e gravou os cadastros sem atribuir a si. Uma segunda sessão já aberta também leu a nova empresa após recarregar. Os 16 códigos de permissão estavam concedidos. A regressão abriu a exportação autenticada sem atribuição individual. | Passou |
| Administrador com atribuições anteriores | Atribuições registradas permanecem. A concessão global cobre também as demais empresas. | A regressão exercitou atribuição explícita e sua remoção parcial com acesso global preservado. O ensaio de migração populada confirmou preservação de atribuições. | Passou |
| Operador em uma empresa | Uma empresa selecionada onde obrigatória e empresa fora do escopo recusada. | A Consulta selecionou a primeira empresa. A consulta de competências da segunda retornou 403 antes da concessão. | Passou |
| Operador em mais de uma empresa | Ambas as empresas atribuídas ficam disponíveis para edição. | Os controles de gravação habilitaram na primeira e na segunda empresa. A busca por registros externos continuou limitada. | Passou |
| Operador em A e Leitor em B | Alterar A, ler B e levar o contexto da empresa ao navegar. | A edição de A persistiu. Em B, o botão de salvar ficou ausente e o POST direto retornou 403 com registro intacto. O link de navegação trouxe `?empresa=2` e a Consulta mostrou B. | Passou |
| Leitor | Cadastro, consulta e histórico no escopo de leitura. | A empresa B permaneceu disponível em leitura após remoção de Operador em A. A regressão negou escrita, exportação e administração, e confirmou a lista de empresas e competências autorizadas. | Passou |
| Recarga e reinício | Contas, registros, contexto e permissões permanecem. | O web foi reiniciado com a mesma base e o mesmo par de binário e assets. As sessões abertas voltaram a consultar B com as respectivas ações. Registros e atribuições foram conferidos. | Passou |
| Busca, paginação e URL forjada | Buscar 107 empresas sem perder resultados, ocultar empresas sem acesso. | O seletor avançou até a quinta página e encontrou o 105º registro fictício pelo nome. A inscrição formatada encontrou a empresa correspondente e a paginação preservou o texto de busca de Trabalhadores. A projeção recusou o alvo forjado para o usuário restrito, retornando seleção nula e lista vazia. | Passou |
| Atribuição e concorrência | Empresa fictícia inexistente recusada. Reenvio e concorrência preservam cardinalidade e auditam uma alteração. | O ID inexistente deixou as atribuições intactas. O formulário aceitou 20 usuários em lote e gravou 20 eventos de auditoria. A tentativa com 21 foi recusada e preservou o conjunto gravado. A suíte anterior verificou envios concorrentes, registro único, auditoria e revogação durante escritas. A suíte transacional conferiu a ordenação, o rollback e a revalidação. | Passou |
| Atualização 0017 → 0018 populada | Preservar contas, papéis da empresa e auditoria, com o mesmo nível de privilégios PostgreSQL. | Os extratos antes e depois coincidiram para contas, papéis empresariais, papéis globais, auditoria, permissões de Operador e Leitor e privilégios verificados. A versão avançou de 17 para 18. | Passou |
| Admissão, fila e fronteira do worker | Trabalho sem aprovação aguarda. Trabalho aprovado publica sob o papel do worker. Web e worker permanecem com privilégios distintos. | `auth_transactions` e `ingest_jobs` verificaram publicação, ausência de tentativas enquanto sem aprovação, isolamento do worker, recusa de aprovação pelo login web e efeitos reais na base. | Passou |
| Cadastro, pendências, rubricas e folha | Preservar escrita, resolução de pendências, expiração de rascunho e exportação. | Suítes descartáveis `registry_http`, `workspace_http`, `consultation_http`, `admin_bootstrap` e teste de expiração da confirmação de rubricas passaram com dados fictícios. | Passou |
| Sessão e moldura da Etapa 1 | Preservar menu por teclado, sessões, proteção CSRF, revogação, recuperação e trilha. | A regressão autenticada habilitou o console e a interface hidratada. Dois contextos Chromium confirmaram teclado, sessão e troca de senha, reenvio de atribuições, timeout, cancelamento, rollback e revogação. | Passou |
| Regressão financeira | Manter valores, fórmulas e validação de planilha em dados fictícios. | Recálculo no LibreOffice confirmou 287 fórmulas por exportação e 266 na referência, sem divergências. Os controles corrompidos produziram 18, 18 e 16 diferenças. | Passou |
| Arquivos e planilhas privados | Exercícios optativos isolados dependem de arquivos do proprietário. | A verificação usou apenas dados fictícios e PostgreSQL descartável. Casos que exigem a especificação, folha e arquivos privados ficaram de fora. | Não executado |
| Implantação ativa | Aplicar a revisão somente após autorização própria. | A inspeção do arquivo instalado e das unidades foi em modo somente leitura. Migração, troca de binário e reinício da instalação ativa ficaram fora da execução. | Não executado |

| Compilação e revisão | Resultado esperado | Observado e evidência | Estado |
|---|---|---|---|
| Formatação e sintaxe | Rust e roteiros passam em suas verificações. | `cargo fmt --all -- --check`, `git diff --check` e `node --check` nos dois roteiros. | Passou |
| Compilação nativa, WASM e release | Par executável e assets otimizados do mesmo código. | Verificações nativa e WASM, build de desenvolvimento e `cargo leptos build --release --cargo-frozen`. Release nativo, WASM e geração de JS concluídos. | Passou |
| Unitários e concorrência de entrada | Suítes padrão verdes e limite de entrada isolado por conta. | 42 testes do módulo eSocial, 36 unitários da aplicação na revisão final e 7 testes HTTP eSocial passaram. O teste optativo do limite de entrada executou 16 tentativas simultâneas e passou na base descartável. | Passou |
| Versão em execução | Saúde do sistema informa a identificação do release. | O Chromium autenticado conferiu `4081c72-fix001-stage2` nas bases nova e atualizada. A rodada visual regenerou o CSS e manteve os hashes do executável, JS e WASM. | Passou |
| Execução do retorno | O par anterior pode iniciar com o esquema que inclui 0018. | O executável instalado e seus assets, executados em porta separada com base descartável já ativada, serviram `/health/live` e a tela Entrar. | Passou |

## Revisão instalada e par testado

A revisão da Etapa 2 foi desenvolvida no worktree FIX-001, a partir do commit `4081c724e6de5514d6fa219b9281ac28b8d1a342`. A versão executada no Chromium identifica-se como `4081c72-fix001-stage2`. A impressão de conteúdo dos arquivos da aplicação e das migrações é `68f1d18210a6e755be328e5cf15bdab3eb647cf2e9ef40624faba338dbf3913a`.

O binário local instalado em `/opt/platform/platform-web` tem SHA-256 `21684a3028a23dfb4912f01ed15f3defb48bb3f83cee3aae8ac82fe7e70e8a25`. A inspeção confirmou o par da Etapa 1, que inicializa uma base descartável até 0017. As unidades `platform-web.service` e `platform-worker.service` estavam inativas. A versão da base ativa não foi consultada.

SHA-256 do release validado, a partir do worktree FIX-001.

```text
f914e3ad6985d9a5bdb7e96a419905328967e0024e38cc6102cc14b20a224366  target/release/platform-web
05c3b4d556bb07211f4bbcfcba306f6c3a9220f2ef093905b7aa03f52d856026  target/site/pkg/platform-web.css
d99d2d2226a14332e86210aeeccc97f9e90666f492059c5e1a6236775fb69f1c  target/site/pkg/platform-web.js
8c4684a2e1e1e8b1a686c9f9ef427195767f8eea2ddfd7fa06b82f9dc6dd0f51  target/site/pkg/platform-web.wasm
```


## Evidência visual

As capturas originais foram obtidas no Chromium autenticado com dados fictícios. A inspeção cobriu a hierarquia da moldura, o seletor aberto, as ações de edição, a leitura, a continuidade do contexto, a mensagem de processamento offline e as três larguras. A captura de Pendências a 390 px revelou cabeçalhos comprimidos. A correção usa a região rolável já existente, preservando os títulos das colunas sem alargar a página. Rótulos do seletor de arquivos vêm do Chromium da estação.

| Tela | 1920×1080 | 1366×768 | 390×844 |
|---|---|---|---|
| Empresas antes da primeira criação | [Captura](capturas-etapa-2/empresas-vazio-1920x1080.png) | [Captura](capturas-etapa-2/empresas-vazio-1366x768.png) | [Captura](capturas-etapa-2/empresas-vazio-390x844.png) |
| Criação independente de conta | [Captura](capturas-etapa-2/criar-conta-1920x1080.png) | [Captura](capturas-etapa-2/criar-conta-1366x768.png) | [Captura](capturas-etapa-2/criar-conta-390x844.png) |
| Atribuição em Acesso às empresas | [Captura](capturas-etapa-2/acesso-empresas-1920x1080.png) | [Captura](capturas-etapa-2/acesso-empresas-1366x768.png) | [Captura](capturas-etapa-2/acesso-empresas-390x844.png) |
| Cadastro com perfil Leitor | [Captura](capturas-etapa-2/empresa-leitura-1920x1080.png) | [Captura](capturas-etapa-2/empresa-leitura-1366x768.png) | [Captura](capturas-etapa-2/empresa-leitura-390x844.png) |
| Busca e paginação | [Captura](capturas-etapa-2/busca-paginada-1920x1080.png) | [Captura](capturas-etapa-2/busca-paginada-1366x768.png) | [Captura](capturas-etapa-2/busca-paginada-390x844.png) |
| Trabalhadores no contexto da empresa | [Captura](capturas-etapa-2/trabalhadores-contexto-1920x1080.png) | [Captura](capturas-etapa-2/trabalhadores-contexto-1366x768.png) | [Captura](capturas-etapa-2/trabalhadores-contexto-390x844.png) |
| Consulta com contexto vindo de Empresas | [Captura](capturas-etapa-2/consulta-contexto-1920x1080.png) | [Captura](capturas-etapa-2/consulta-contexto-1366x768.png) | [Captura](capturas-etapa-2/consulta-contexto-390x844.png) |
| Pendências com empresa de trabalho | [Captura](capturas-etapa-2/pendencias-contexto-1920x1080.png) | [Captura](capturas-etapa-2/pendencias-contexto-1366x768.png) | [Captura](capturas-etapa-2/pendencias-contexto-390x844.png) |
| Rubricas com retorno à Consulta | [Captura](capturas-etapa-2/rubricas-contexto-1920x1080.png) | [Captura](capturas-etapa-2/rubricas-contexto-1366x768.png) | [Captura](capturas-etapa-2/rubricas-contexto-390x844.png) |
| Importação de eventos | [Captura](capturas-etapa-2/importacao-1920x1080.png) | [Captura](capturas-etapa-2/importacao-1366x768.png) | [Captura](capturas-etapa-2/importacao-390x844.png) |
| Histórico de importações | [Captura](capturas-etapa-2/historico-1920x1080.png) | [Captura](capturas-etapa-2/historico-1366x768.png) | [Captura](capturas-etapa-2/historico-390x844.png) |

| Critério visual | Esperado | Observado | Estado |
|---|---|---|---|
| Interface e ações nas três resoluções | A lista, a seleção e as ações mantêm o alcance esperado. Conteúdo longo rola na região correspondente. | 33 PNGs do par final, 11 a 1920×1080, 11 a 1366×768 e 11 a 390×844. Após a correção, a tabela de Pendências rolou dentro da região a 390 px e a página permaneceu dentro da largura da janela. | Passou |

## Ambiente e gestão de recursos

| Item | Registro |
|---|---|
| Revisão e diretório | Branch `fix-001-stage-1`, commit base `4081c724e6de5514d6fa219b9281ac28b8d1a342`, worktree `/home/dev/projects/platform-bootstrap-fix-001`. A cópia `main` manteve seus arquivos modificados e não rastreados. |
| Espaço e memória | 104 GiB disponíveis antes e 105 GiB após a execução, segundo `df -h /`. Uso de inodes de 4% nas duas medições. Memória disponível de 8,5 GiB antes e 10 GiB após concluir e limpar. |
| Artefatos preservados | `target/` da Etapa 2 com 9,1 GiB, incluindo 6,3 GiB em `debug/`, 1,4 GiB em `release/`, 1,3 GiB em `front/` e 3,5 MiB em `site/`. As 33 capturas permanentes somam aproximadamente 2,4 MiB em `docs/fix-001/capturas-etapa-2/`. |
| Bases e diretórios descartáveis | Cluster PostgreSQL 17 inicializado em `/tmp/fix001-stage2-validation/db`, com 16 bases UTF8 para onboarding, migração, consulta, cadastro, pendências, bootstrap, autorização e ingestão. O diretório também continha TLS descartável, perfis Chromium, arquivos fictícios, cópia do par de desenvolvimento e logs de teste. |
| Processos | PostgreSQL temporário no socket Unix da porta 56562. Instâncias web e Chromium apenas nas portas locais 18662, 18663 e 18664. O worker foi exercitado pelas suítes de integração com papel dedicado. As instâncias web, worker de teste, Chromium e PostgreSQL foram encerradas. A verificação final encontrou os listeners temporários encerrados. |
| Limpeza | Após preservar as 33 capturas e conferir os hashes, a árvore privada da validação foi removida, recuperando cerca de 417 MiB. Arquivos auxiliares da etapa foram removidos. Artefatos de compilação e dados do proprietário foram preservados. |
| Limitações e manutenção | A compilação inicial atingiu um limite do compilador Rust, corrigido na composição da moldura. A execução final teve espaço e memória disponíveis. Preserve o par de release até o aceite. Revise caches de compilação em uma manutenção aprovada se o espaço diminuir. |

O aceite do proprietário permanece pendente. O banco ativo e os serviços instalados foram preservados.
