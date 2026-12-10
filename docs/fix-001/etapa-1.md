# FIX-001 — Relatório de implementação da Etapa 1

A Etapa 1 reúne as telas autenticadas em uma moldura reutilizável e apresenta entrada e ativação com a mesma identidade visual. A cópia de trabalho `fix-001-stage-1` foi criada a partir de `identity-security-remediation`, no commit `3ecde00933e37630a66054bf6acd665011eff01b`. O checkout `main` preserva as sete modificações e os quatro arquivos não rastreados identificados no [plano aprovado](plano-aprovado.md).

## Fluxo anterior e novo

| Tarefa | Antes | Agora |
|---|---|---|
| Entrar e ativar conta | O cartão de entrada incluía a navegação da conta. Uma tentativa inválida de ativação podia terminar em uma resposta avulsa. | **Entrar** e **Ativar conta ou redefinir senha** exibem o formulário da tarefa e a ajuda pertinente. Código inválido ou senha fora dos requisitos reapresentam o formulário, com mensagem e os mesmos códigos HTTP. |
| Navegar no trabalho | A visão geral e a barra lateral ofereciam destinos fixos. O eSocial abria Importar mesmo quando a sessão tinha acesso somente à consulta ou ao histórico. | A barra lateral agrupa Cadastro, Departamento Pessoal e Administração. O eSocial abre **Consultar**, quando permitido, ou a primeira seção autorizada. A trilha indica a posição e o cabeçalho oferece ajuda. A visão geral oferece atalhos dentro das permissões da sessão. |
| Usar o console | A Administração tinha um documento próprio, com outra navegação, e o usuário perdia o menu de conta ao abrir a área administrativa. | **Administração** conserva a barra lateral e o menu de conta. Dentro da área, **Pessoas e acessos**, **Operação** e **Auditoria e segurança** agrupam as rotas vigentes. Ações administrativas usam os formulários nativos correspondentes. |
| Alterar senha, ver sessões ou sair | **Minha conta** ou o rodapé da tela de sessões levava às ações da conta. O administrador via um segundo link de Administração no cabeçalho. | Abrir **Minha conta** junto ao nome de usuário, selecionar **Alterar senha**, **Minhas sessões** ou **Sair**. Sair envia o formulário autenticado e volta para a entrada. |
| Trabalhar em tela estreita | As navegações principais e da área ocupavam várias linhas antes do título. | **Menu** abre a própria barra lateral como painel. **Fechar**, Escape e clique fora fecham o painel. A conta abre no cabeçalho. A navegação da área quebra linhas de acordo com a largura. |

## Estrutura e reuso

`AppFrame` é o componente de moldura usado pelo roteador Leptos e pelo renderizador das respostas de conta e Administração do Axum. O catálogo de telas em `app_shell.rs` alimenta barra lateral, navegação de área e trilha. O middleware consulta a autorização de cada destino listado. A versão hidratada lê o mesmo estado de apresentação renderizado pelo servidor no documento. As requisições e transações continuam sob as validações de sessão, CSRF, rota, recurso e empresa existentes.

Login, ativação e ajuda pública usam o cartão de entrada. As páginas operacionais reaproveitam o roteador e as vistas Leptos existentes. O console e a conta reaproveitam os corpos dos formulários nativos, consultas, confirmações e regras de recuperação. Foram retirados a navegação administrativa em HTML montada separadamente, a navegação isolada de conta, a folha de estilo embutida e as regras antigas de layout móvel. A folha principal reúne margens, tipografia, foco, marca, estados de controles e estilos das tabelas administrativas.

A navegação da moldura usa links de documento para que cada entrada de área passe pelo middleware. Os filtros, a escolha de empresa e as ações internas de cada tela seguem seu fluxo atual. A projeção de capacidades por empresa e por registro, o seletor pesquisável e o contexto persistente pertencem à Etapa 2.

## Arquivos

| Arquivo | Alteração |
|---|---|
| `src/app_shell.rs` | Novo. Concentra catálogo de rotas da moldura, componentes de navegação, conta, entrada e renderização nativa. |
| `src/app.rs` | Integra a moldura às rotas Leptos e reorganiza os atalhos da visão geral. |
| `src/lib.rs` | Declara o módulo da moldura. |
| `src/auth/guard.rs` | Prepara os dados de apresentação para documentos autenticados e usa a moldura na resposta de acesso negado por rota. |
| `src/auth/mod.rs` | Expõe ao shell o resultado da política vigente para o destino e a prova de formulário da sessão. |
| `src/auth/accounts.rs` | Mantém a ativação no formulário ao apresentar erros usuais, preservando status e auditoria. |
| `src/auth/accounts/pages.rs` | Integra entrada, ativação, senha, sessões pessoais, usuários, códigos e ajuda à apresentação compartilhada. |
| `src/auth/accounts/administration.rs` | Renderiza a resposta administrativa depois da transação, preservando o resultado da criação, da recuperação e das demais operações. |
| `src/auth/accounts/admin_panel.rs` | Substitui o documento e a navegação paralelos pelo renderizador comum. |
| `src/auth/accounts/admin_access.rs` | Integra funções e atribuições à moldura. |
| `src/auth/accounts/admin_jobs.rs` | Integra Processamentos à moldura. |
| `src/auth/accounts/admin_system.rs` | Integra Saúde, Diagnóstico, Configurações e Ajuda administrativa à moldura. |
| `style/main.css` | Consolida estilos de entrada, controles nativos e layout adaptável. |
| `style/auth.css` | Removido. Os estilos pertinentes passaram à folha principal. |
| `scripts/test-auth-browser.mjs` | Exercita a moldura autenticada, menus por teclado, erros de ativação, saída nativa e capturas da Etapa 1, além das regressões existentes. |
| `tests/esocial_http.rs` | Verifica uma única moldura em SSR em rotas operacionais e preserva a verificação do formulário de prévia. |
| `docs/fix-001/plano-aprovado.md` | Novo. Registra a base, as decisões, o desenho e as etapas aprovadas. |
| `docs/fix-001/etapa-1.md` | Novo. Registra implementação, aceite técnico, evidência e retorno. |

## Banco, implantação e retorno

O esquema usado é o da base aprovada, com migrações 0001–0017. A etapa dispensa novas migrações, dependências, ajustes de configuração e serviços. Para preparar o par de artefatos a partir da cópia de trabalho autorizada, execute `cargo leptos build --release --cargo-frozen`. Na implantação autorizada, publique `target/release/platform-web` e `target/site` da mesma compilação pelo procedimento vigente de instalação e reinicie o serviço web. Confira a página de entrada, a folha em `/pkg/`, a hidratação em uma tela autenticada e a navegação administrativa. As credenciais e o processador mantêm a configuração existente.

Para retornar, restaure o binário autenticado e os assets correspondentes da publicação anterior, reinicie o web e confirme entrada, Administração e carregamento do WASM. Preserve a base, as contas, as sessões, a auditoria e os dados operacionais. A validação da etapa ocorreu somente em ambiente descartável.

## Limites e desvios

A Etapa 1 executa os controles de **navegação por rota** usando a política existente. Os controles internos por empresa ou por registro continuam sujeitos às etapas aprovadas posteriores. O seletor de empresa, a criação por `companies.create` sem leitura cadastral, a consolidação da edição de atribuições, a paginação e os estados específicos da entrada na fila permanecem no escopo futuro. Os bloqueios de importação normal, da pasta do servidor e da sobrescrita concorrente continuam documentados no plano.

O cabeçalho reserva o lugar funcional do contexto na evolução da navegação. As páginas operacionais continuam com os seletores atuais. As páginas nativas podem ser usadas sem hidratação, e os controles Leptos mantêm hidratação. Nenhuma rotina financeira, de publicação ou de conciliação foi modificada. As funções que já excediam 150 linhas foram revisadas no trecho de integração. A adaptação do middleware fica depois da decisão de autorização, preservando a ordem das verificações de sessão, origem, rota e recurso.

## Resultados da validação

| Critério | Resultado esperado | Evidência observada | Estado |
|---|---|---|---|
| Formatação e compilação | Código formatado, servidor nativo e WASM compilados e assets disponíveis. | `cargo fmt --all -- --check`, `git diff --check`, `cargo leptos build --cargo-frozen` e verificação WASM concluíram com sucesso. No Chromium, CSS, JavaScript e WASM retornaram HTTP 200 e **Atualizar** refletiu uma alteração persistida. | Passou |
| Unitários e regressões HTTP | Preservar autenticação, cadastro, eSocial e cálculo. | `scripts/verify.sh` concluiu com 42 testes do módulo eSocial, 36 testes do aplicativo e sete testes HTTP do eSocial aprovados na execução padrão. A suíte conferiu que os testes esperados de planilha estavam presentes. | Passou |
| PostgreSQL descartável | Preservar autorização, persistência e transações. | Oito testes aprovados em `registry_http`, `consultation_http`, `workspace_http`, `ingest_jobs`, `auth_transactions`, `admin_bootstrap` e na expiração de rascunho de Rubricas. Conferiram registros, auditoria, isolamento, confirmação, tentativas e publicação. | Passou |
| Workbook sintético | Recalcular os três arquivos sem diferenças e detectar controles corrompidos. | LibreOffice recalculou 287, 287 e 266 fórmulas com zero diferenças. Os controles corrompidos produziram 18, 18 e 16 diferenças. | Passou |
| Entrada, ativação e conta | Entrar por formulário, lidar com código recusado e sair de forma protegida. | Dois contextos reais no Chromium 156 via HTTPS. Ativação, recusa de reutilização, erro de entrada, troca de senha, reset, revogação e expiração foram verificadas. **Sair** no menu removeu a sessão e o pedido seguinte à API foi recusado. | Passou |
| Rotas e escopo | Uma moldura por tela, destinos autorizados e guardas do servidor preservados. | A suíte abriu as 12 telas do console, a conta e as telas operacionais. Verificou Administração sem folha, com atribuições, Leitor e acesso direto negado. O formulário de empresa hidratado gravou a empresa autorizada e o teste confirmou o valor no PostgreSQL. | Passou |
| Uma e várias ocorrências, concorrência | Atribuições individuais e em lote preservam resultado, auditoria e isolamento entre sessões. | A suíte executou atribuição e repetição em lote, revogação, concorrência de autorização, cancelamento e reversão de transações. Conferiu os efeitos persistidos. | Passou |
| Teclado e larguras | Menu e conta funcionam por teclado. Conteúdo cabe a 1920×1080, 1366×768 e 390×844. | Enter abriu os controles e Escape fechou a navegação reduzida. Nas capturas, cada tela teve um título principal, uma área principal e largura total dentro da viewport. A inspeção visual orientou a remoção da altura antiga do painel móvel, duas colunas de indicadores e o ajuste da tabela de sessões. | Passou |
| Recarga e reinício | Sessão, acesso e dados persistem no mesmo ambiente após reiniciar o web. | Uma nova empresa fictícia apareceu após **Atualizar**. Após reiniciar o servidor, a mesma sessão aberta no Chromium acessou a visão geral e a conta e mostrou a contagem atualizada. | Passou |
| Dados privados, compilação de release e matriz das etapas seguintes | Exercícios reservados ao ambiente ou à etapa pertinente. | A execução usou dados fictícios, build de desenvolvimento e a matriz aplicável à Etapa 1. A compilação de release, o uso de arquivos privados e os novos fluxos das Etapas 2–5 ficaram fora desta execução. | Não executado |

As primeiras rodadas identificaram uma falha de hidratação e regras antigas de CSS conflitantes. A implementação passou a ler os dados síncronos da própria moldura na hidratação, e as regras móveis antigas foram removidas. Também foi necessário alinhar o binário e os assets do mesmo build, cumprir os nomes e diretórios exigidos pelas suítes descartáveis e repetir o recálculo com os recursos locais de processo do LibreOffice. As execuções finais dos critérios correspondentes passaram.

## Evidência visual

As 28 capturas originais abaixo foram feitas no Chromium com dados fictícios. Foram inspecionados os títulos, a navegação de Administração e Conta, o alcance das ações, os formulários e o comportamento do menu em tela estreita. Em Empresas, os dois registros fictícios estavam carregados. Na consulta, o seletor de empresas estava carregado e aguardava seleção.

| Tela | 1920×1080 | 1366×768 | 390×844 |
|---|---|---|---|
| Entrada | [Captura](capturas/entrada-1920x1080.png) | [Captura](capturas/entrada-1366x768.png) | [Captura](capturas/entrada-390x844.png) |
| Ativação | [Captura](capturas/ativacao-1920x1080.png) | [Captura](capturas/ativacao-1366x768.png) | [Captura](capturas/ativacao-390x844.png) |
| Visão geral | [Captura](capturas/visao-geral-1920x1080.png) | [Captura](capturas/visao-geral-1366x768.png) | [Captura](capturas/visao-geral-390x844.png) |
| Empresas | [Captura](capturas/empresas-1920x1080.png) | [Captura](capturas/empresas-1366x768.png) | [Captura](capturas/empresas-390x844.png) |
| Consulta de horas extras | [Captura](capturas/horas-extras-1920x1080.png) | [Captura](capturas/horas-extras-1366x768.png) | [Captura](capturas/horas-extras-390x844.png) |
| Administração | [Captura](capturas/administracao-1920x1080.png) | [Captura](capturas/administracao-1366x768.png) | [Captura](capturas/administracao-390x844.png) |
| Usuários | [Captura](capturas/usuarios-1920x1080.png) | [Captura](capturas/usuarios-1366x768.png) | [Captura](capturas/usuarios-390x844.png) |
| Minhas sessões | [Captura](capturas/conta-1920x1080.png) | [Captura](capturas/conta-1366x768.png) | [Captura](capturas/conta-390x844.png) |
| Alterar senha | [Captura](capturas/senha-1920x1080.png) | [Captura](capturas/senha-1366x768.png) | [Captura](capturas/senha-390x844.png) |
| Menu aberto | — | — | [Captura](capturas/menu-aberto-390x844.png) |

**Estado da etapa:** implementação e validação técnica concluídas. Aceite do fluxo pelo proprietário pendente.
