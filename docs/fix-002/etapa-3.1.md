# FIX-002 E3.1 — Consolidação da Consulta e correção de rubricas

## Resumo

A E3 deixava de transportar `catalog_id` e `profile_id` da Consulta para a conferência de Médias. O resolvedor recebia apenas empresa e janela, consultava atribuições vigentes e exceções empresariais e a tela mostrava acumuladores vazios como zero. A fixture anterior usava uma exceção direta da empresa, portanto passava mesmo sem a configuração compartilhada. A falha foi reproduzida com PostgreSQL descartável e sessão autenticada no Chromium.

A correção unifica a entrada **eSocial → Consultar**, compartilha leitura e classificação das parcelas publicadas e registra os critérios e as evidências que o operador conferiu ao salvar. Os dados reais do relato de aceite da E3 ficaram fora dos testes e do histórico Git.

## Fluxo anterior e atual

Antes, o usuário configurava a classificação na Consulta de horas extras e abria Médias por outro link. Médias usava o perfil automático da empresa. Era possível salvar decisões de competência e divisor sem deixar registro da configuração financeira usada.

Agora:

1. Abra **eSocial → Consultar** e selecione a empresa. **Histórico de horas extras** abre na rota principal. O endereço anterior `/esocial/medias` abre **Conferência por vínculo** na mesma página.
2. Escolha catálogo e perfil explícitos ou mantenha o automático. Alternar entre os modos preserva a seleção e o rascunho da mesma empresa. A troca de empresa e o descarte de um rascunho seguem a confirmação.
3. Na Conferência, informe finalidade, referência e janela. A referência procura o gozo que inclui a data. A tela distingue um gozo ausente na referência de uma janela sem afastamento confirmado.
4. Busque e selecione vínculos. Confira a configuração por competência, as datas documentais e a composição da base por código e tabela. As competências excluídas permanecem visíveis. Quantidades e dinheiro têm estados próprios.
5. Selecione competências, escolha o divisor e recalcule. Inclua uma justificativa e salve se a sua conta tiver permissão. Uma alteração de regra, evidência ou versão exige atualização e confirmação. Em disputa, o rascunho local pode ser reaproveitado sobre a versão salva após confirmação explícita.
6. No Histórico, continue usando os filtros, os agrupamentos, a memória e o download XLSX por `payroll.export`. A memória mostra período da parcela e apuração. O XLSX segue o recorte histórico aplicado na tela.

## Arquitetura e regras

- O servidor resolve `RuleSelection` em `consultation_http/configuration.rs`. As duas leituras usam `consultation_http/movements.rs` e o mesmo resolvedor de código/tabela e de exceções. A aritmética de inclusão e soma decimal é compartilhada no crate `module-esocial`.
- O Histórico usa a janela, o agrupamento e o escopo de classificação históricos. A Conferência usa o vínculo identificado, parcelas mensais cuja apuração coincide com o período, evidência documental E1/E2 e as decisões E3. A memória identifica a regra aplicada e as diferenças de recorte. O conjunto conhecido coincide quando política, dados, filtros e recorte coincidem.
- A configuração mostra origem automática ou explícita em cada campo, lacunas de catálogo ou perfil, faixa da atribuição efetivamente empregada e vigência da definição ou exceção. As rubricas em revisão mantêm o motivo. O lançamento original aparece separado do que entrou na base.
- Valor e horas distinguem conhecido, zero confirmado, subtotal parcial, indisponível, sem parcela aplicável, sem remuneração publicada e sem evidência. Uma média sem parcelas aplicáveis fica indisponível para aquele indicador. Os três divisores são aplicados individualmente. A Conferência preserva a distinção entre ausência de evidência, férias e seleção do operador.
- A resolução e a publicação trabalham com as tabelas existentes. Consultar usa `payroll.read`. Gravar também exige `relationships.resolve`. A operação verifica a sessão, a empresa, o vínculo, as permissões, a versão otimista e a base conferida. O save usa a ordem de bloqueios da publicação e da resolução de vínculos, além do bloqueio compartilhado de configurações. Auditoria e inserção da revisão são atômicas.
- A assinatura de regras considera seleção, configuração por competência, definições e suas revisões, indicadores, exceções e respectivas vigências. A assinatura de evidências cobre emprego, fatos documentais, parcelas efetivas e identidade das fontes. A assinatura da conferência vincula as duas à janela, ao vínculo e ao rascunho. A ordenação dos conjuntos é canônica. As assinaturas detectam alterações e não armazenam um resultado financeiro histórico completo.

## Banco e compatibilidade

A 0021 adiciona `calculation_basis jsonb` opcional em `esocial.payroll_average_revisions`. Os estados anterior e posterior, autor, data, justificativa e chave de versão permanecem na trilha existente. Revisões anteriores exibem **Configuração não registrada**. A nova versão é acrescentada, com base e assinaturas, depois de ser reconferida. Não há backfill, mudança de regra de acesso ou concessão nova ao PostgreSQL.

As migrações 0001–0020 foram comparadas byte a byte com `ec637ce`. Os endpoints históricos continuam com o contrato anterior. O endpoint de apresentação acrescenta dados de configuração e apuração. A rota anterior de salvamento continua disponível e exige a confirmação retornada pela conferência. Uma submissão antiga sem essa confirmação recebe 409 e pode ser refeita após recálculo. A atualização não requer mudança do contrato do worker.

## Validação e comparação financeira

| Validação | Esperado | Observado | Status |
| --- | --- | --- | --- |
| Catálogo e perfil explícitos, automático e vigências | Usar a seleção explícita mesmo sem atribuição, aplicar o automático apenas na sua vigência e identificar as lacunas. | O cenário que apresentava zeros voltou a R$ 100,00 e 2 h por competência com o catálogo e perfil compartilhados. A atribuição automática parcial deixou junho indisponível. O perfil inválido recebeu 400. | Passou |
| Rubricas exatas, genéricas e exceções | Manter códigos de tabelas diferentes separados e aplicar definição ou exceção vigente. | `HX/FOLHA`, `HX/OUTRA` e `HX/TERCEIRA` tiveram inclusões diferentes. A exceção genérica de junho prevaleceu na competência e deixou maio intacto. A composição exibiu a vigência e a origem. | Passou |
| Paridade e precisão decimal | Para o mesmo recorte, conferir valores e horas mensais por rubrica e vínculo. | As 13 linhas sintéticas do vínculo, mês a mês, coincidiram em código, tabela, valor e horas. Os testes da Consulta e a memória histórica preservaram recortes, quantidade ausente e estados de cobertura. | Passou |
| Afastamentos, seleção e divisores | Preservar períodos, seleção individual, excluídos visíveis e três métodos de divisor. | A janela cobriu 13 competências, com 27 dias de férias em maio e três em junho. No Chromium, 12 meses deram R$ 91,67. A exclusão adicional manteve o mês na memória e o divisor fixo 10,5 produziu R$ 95,24 sobre R$ 1.000,00. Ocorrência, divisor zero e exclusão do numerador foram conferidos na UI ou no PostgreSQL, conforme o caso. | Passou |
| Zero, cobertura e pendências | Tratar zero explícito, ausência, falta de quantidade e resultado parcial de forma distinta. | A fixture manteve agosto como zero confirmado. O teste de publicação adicional mostrou subtotal de R$ 125,00, rubrica pendente e média inconclusiva. Após desativar a contagem de horas, o Chromium exibiu “Sem parcelas de horas aplicáveis” e média de horas indisponível. | Passou |
| Capacidade e identidade | Suportar zero, um, dezenas e o limite documentado, com escopo de vínculo. | A interface começou sem seleção, conferiu um vínculo e exibiu 31 resultados após busca e paginação. A API autenticada testou lote vazio, 60 válidos e 61 barrados com 400. Vínculos da mesma pessoa não compartilham decisões. | Passou |
| Versão, configuração e evidências após confirmação | Gravar estado, autor, configuração e auditoria, rejeitando concorrência e alterações materiais. | Dois saves concorrentes retornaram 200 e 409. A troca de regra produziu conflito de regras no Chromium com a justificativa preservada. A publicação sintética mudou a assinatura de evidências e recusou a gravação anterior. Após recálculo e nova confirmação, a nova versão foi persistida. O teste unitário confirmou independência da ordem dos registros. | Passou |
| Segurança e reinício | Restringir o escopo e revalidar autorização, com leitura sem gravação para o leitor. | Foram recusados empresa e vínculo externos, conta sem sessão, gravação pela leitora e a autorização revogada durante o save. A exportação foi revalidada após revogação. O Chromium reabriu a seleção e a configuração da revisão depois de reiniciar o app. | Passou |
| Navegação e inspeção Chromium | Integrar Histórico e Conferência, conservar rascunhos, manter rotas antigas e permitir operação nas três larguras. | Entrada antiga abriu Conferência. A troca por teclado entre modos preservou a seleção e as decisões. O roteiro autenticado no release gerou e verificou capturas em 1920×1080, 1366×768 e 390×844, sem rolagem horizontal na página. As tabelas largas têm rolagem própria. | Passou |
| Baseline histórico e XLSX | Preservar contratos, precisão, valores, fórmulas e caches. | JSON idêntico ao baseline em taxa omitida, zero explícito, taxa precisa e meses decorridos. Cada XLSX desses quatro cenários manteve oito abas e 365 fórmulas, além dos valores e caches. A taxa textual foi equivalente à fracionária e o envio dos dois formatos foi recusado. No catálogo e perfil explícitos, o detalhe mensal teve JSON idêntico e o XLSX preservou seis abas e 122 fórmulas e caches. A normalização do comparador se limitou ao horário e à versão de geração. | Passou |
| Compilação e verificação padrão | Construir nativo e WASM e executar regressões financeiras com dados fictícios. | Formatação e diff passaram. Builds Leptos nativo/WASM de desenvolvimento e release passaram, assim como o check WASM final. A verificação padrão executou 52 testes do crate eSocial, 40 unitários da aplicação e sete HTTP. O LibreOffice recalculou 287 fórmulas em cada saída e 266 na referência, sem diferenças nas planilhas corretas. Os controles adulterados foram detectados. | Passou |
| PostgreSQL, upgrade e regressões | Aplicar 0021 em instalação limpa e sobre 0020, mantendo revisão anterior, publicação e limites de papel. | Passaram 11 integrações descartáveis de E1, E2, E3, Consulta, cadastro, ingestão, lote, bootstrap, duas de autorização e expiração na guarda do catálogo. O teste de E1 usou o worker de `654be1b`. A revisão criada antes da 0021 manteve os campos originais e a base de cálculo nula. O binário histórico consultou e exportou sobre o esquema 0021. O save não alterou a impressão digital das remunerações efetivas na fixture. | Passou |
| Dados privados e implantação | Validar esta entrega em desenvolvimento e preservar ambiente ativo. | As verificações que exigem arquivos privados ou implantação ficam fora desta execução. A comparação foi feita com fontes fictícias. | Não executado |

## Capturas inspecionadas

O Chromium inspecionou a navegação e os resultados do release com contas, empresas e vínculos fictícios. A revisão em 390×844 mostra a média indisponível quando nenhuma rubrica conta horas.

- Histórico. [1920×1080](capturas-e3.1/consulta-aplicada-1920x1080.png) · [1366×768](capturas-e3.1/consulta-aplicada-1366x768.png) · [390×844](capturas-e3.1/consulta-aplicada-390x844.png).
- Memória histórica. [1920×1080](capturas-e3.1/consulta-detalhe-1920x1080.png) · [1366×768](capturas-e3.1/consulta-detalhe-1366x768.png) · [390×844](capturas-e3.1/consulta-detalhe-390x844.png).
- Conferência. [1920×1080](capturas-e3.1/consulta-conferencia-1920x1080.png) · [1366×768](capturas-e3.1/consulta-conferencia-1366x768.png) · [390×844](capturas-e3.1/consulta-conferencia-390x844.png).
- Configuração por competência. [1920×1080](capturas-e3.1/consulta-configuracao-1920x1080.png) · [1366×768](capturas-e3.1/consulta-configuracao-1366x768.png) · [390×844](capturas-e3.1/consulta-configuracao-390x844.png).
- Competências, férias e exclusão. [1920×1080](capturas-e3.1/consulta-competencias-1920x1080.png) · [1366×768](capturas-e3.1/consulta-competencias-1366x768.png) · [390×844](capturas-e3.1/consulta-competencias-390x844.png).
- Divisor e revisão. [1920×1080](capturas-e3.1/consulta-revisao-1920x1080.png) · [1366×768](capturas-e3.1/consulta-revisao-1366x768.png) · [390×844](capturas-e3.1/consulta-revisao-390x844.png).

## Inventário

| Arquivo | Alteração |
| --- | --- |
| `crates/module-esocial/src/consultation.rs` | Tipos de seleção, aplicação e vigência, mais metadado de apuração para a apresentação. |
| `crates/module-esocial/src/consultation/calculate.rs` | Seleção e soma comuns de moeda e horas, com a regra efetivamente encontrada. |
| `crates/module-esocial/src/payroll_averages.rs` | Serialização dos fatos documentais para assinatura. |
| `crates/module-esocial/src/payroll_review.rs` | Contratos de configuração, confirmação, composição e estados financeiros. |
| `crates/module-esocial/src/payroll_review/calculate.rs` | Subtotais e médias por indicador, composição por rubrica e tratamento de pendências. |
| `migrations/0021_payroll_review_configuration.sql` | Coluna aditiva para a base conferida. |
| `src/consultation_http.rs` | Integração da configuração e leitura mensal compartilhadas com os endpoints históricos. |
| `src/consultation_http/configuration.rs` | Novo carregador único de atribuições, regras, exceções e vigências. |
| `src/consultation_http/movements.rs` | Nova leitura comum de parcelas publicadas com os recortes histórico e por vínculo. |
| `src/consultation_http/repository.rs` | Adaptação histórica da configuração e das parcelas, com apuração na memória. |
| `src/consultation_http/presentation.rs` | Projeção dos dados adicionais da tela. |
| `src/consultation_view.rs` | Campos aditivos do contrato de apresentação. |
| `src/consultation_export/tests.rs` | Adaptação da fixture do exportador ao tipo de proveniência. |
| `src/consultation_http/workbook_check/fixture.rs` | Adaptação da fixture do verificador ao tipo de proveniência. |
| `src/consultation_http/workbook_check/private.rs` | Adaptação à projeção adicional do repositório histórico. |
| `src/payroll_workspace.rs` | Recebimento de configuração e confirmação, com conflito específico para dados alterados. |
| `src/payroll_workspace/confirmation.rs` | Novas assinaturas canônicas de regras, evidências e conferência. |
| `src/payroll_workspace/repository.rs` | Fatos e configuração reaproveitados pela leitura e pela gravação. |
| `src/payroll_workspace/revisions.rs` | Gravação transacional da base e verificação de concorrência. |
| `src/ingest_jobs.rs` | Acesso interno ao bloqueio compartilhado de publicação. |
| `src/ingest_jobs/reconcile_store.rs` | Leitura coordenada com o bloqueio de publicação existente. |
| `src/rubric_http.rs` | Constante compartilhada para o bloqueio de configuração. |
| `src/app.rs` | Entradas antiga e principal usam a mesma página. |
| `src/app_shell.rs` | Navegação e breadcrumb do fluxo único. |
| `src/consultation_page.rs` | Seletor comum de catálogo e perfil, modos e memória histórica. |
| `src/consultation_page/configuration.rs` | Tabela comum da configuração por competência. |
| `src/payroll_workspace_page.rs` | Painel da Conferência na Consulta e orientação da referência de férias. |
| `src/payroll_workspace_page/report.rs` | Memória, estados financeiros, configuração salva e resolução de conflito de revisão. |
| `src/payroll_workspace_page/state.rs` | Estado dos vínculos e rascunhos, atualização e salvamento com confirmação. |
| `style/main.css` | Estilos pontuais de modos, configuração e memória. |
| `tests/support/payroll_e3.sql` | Catálogo e perfil compartilhados para o cenário de reprodução. |
| `tests/esocial_http.rs` | Regressão da moldura, da rota anterior e da configuração compartilhada nos dois modos. |
| `tests/payroll_review.rs` | Regressões por competência e rubrica, escopo, concorrência e alteração material. |
| `scripts/test-auth-browser.mjs` | Seleção e ciclo de vida do ensaio E3.1 autenticado. |
| `scripts/test-fix002-e31.mjs` | Fluxo completo da Conferência e capturas Chromium com dados fictícios. |
| `docs/fix-002/etapa-3.1-plano.md` | Diagnóstico, desenho e plano aprovados. |
| `docs/fix-002/etapa-3.1.md` | Relatório de entrega. |
| `docs/fix-002/capturas-e3.1/` | Arquivos PNG indicados nas ligações da seção de evidência visual. |

A moldura compartilhada, seletor de empresa, componente de busca, controles de competência, números decimais e exportador existentes foram reaproveitados. Foi retirada a página própria de Médias e o seu segundo item de navegação. O componente de Conferência permanece integrado à Consulta. Nenhum arquivo foi removido ou renomeado.

## Desvios

A consolidação seguiu a ordem A, B, C e D. O ensaio visual apontou um acumulador de horas vazio na média do vínculo quando nenhuma rubrica contava horas. A validação desse caso foi incorporada ao roteiro de Chromium e aos testes do PostgreSQL.

## Limitações e decisões do DP

As assinaturas permitem detectar alteração e a identificação das regras e das fontes, com os limites de retenção já existentes. Reconstruir integralmente um resultado antigo após substituição de fatos ou regras exigiria uma versão integral da base. Configurações são associadas a uma sequência de revisões por vínculo, finalidade, referência, janela e política.

As diferenças entre apuração, período da parcela e agrupamento continuam explícitas. Políticas definitivas de férias, conversão salarial, reflexos, finalidades e o XLSX da Conferência dependem dos incrementos aprovados separadamente e de confirmação do DP. O cálculo histórico segue como referência. O data picker nativo usa a localidade do Chromium ou do sistema do usuário. A captura em `en-US` mostra a ordem desse ambiente no campo nativo, enquanto a memória textual usa datas em português brasileiro.

Em 390 px, a coluna Código/tabela na memória histórica pode quebrar o título em várias linhas. O detalhe continua acessível pela rolagem local.

## Implantação e rollback

Somente em implantação autorizada, no commit local aprovado, construir o binário e os assets juntos:

~~~bash
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
PLATFORM_BUILD_ID="$(git rev-parse HEAD)" cargo leptos build --release --cargo-frozen
read -rsp 'DATABASE_URL do proprietário: ' FIX002_OWNER_URL
printf '\n'
DATABASE_URL="$FIX002_OWNER_URL" target/release/platform-web --migrate
unset FIX002_OWNER_URL
~~~

Antes de publicar, preserve o binário e os assets instalados em um diretório de backup autorizado e registre seus hashes. Conferir o destino e a 0021 em `_sqlx_migrations` com a conta proprietária. Publicar o par `target/release/platform-web` e `target/site` pelo procedimento instalado, com `sudo bash deploy/install-app.sh` durante a janela autorizada. O instalador coordena a troca do binário compartilhado pelos serviços web e worker. Confirmar o identificador em **Saúde do sistema**, abrir a Consulta autenticada, confirmar a configuração por competência e baixar o XLSX histórico. Manter a credencial restrita atual do serviço web.

Para rollback, restaurar o par binário/assets de `ec637ce` e manter 0021, as revisões gravadas e a auditoria. Suspender gravações da Conferência durante o rollback, pois o web anterior não verifica as novas assinaturas. O migrador antigo não deve ser usado numa base com 0021. Ao voltar à E3.1, conferir uma revisão salva e comparar sua configuração atual. O rollback não exige apagar remunerações nem reversão de schema.

## Recursos e entrega

A entrega foi feita no worktree `/home/dev/projects/platform-bootstrap-fix-002`, branch `fix-002-base`, a partir de `ec637ce`. Os commits A, B e C são `3163c5f`, `2fdf749` e `877c427`. O commit que contém este relatório é a entrega D, com o fluxo unificado e as evidências.

- O disco do worktree tinha 97 GiB livres antes e depois. Os artefatos mantidos incluem 4,1 GiB em `target/debug`, 1,4 GiB em `target/front`, 1,5 GiB em `target/release` e 3,9 MiB em `target/site`. Os pares de release e as 18 capturas da entrega são os artefatos de aceitação retidos.
- Foram usados clusters PostgreSQL 17 UTF-8 por socket privado, armazenamento sintético, servidores HTTPS, Chromium e workers de regressão. Na última matriz de integração foram criados 11 bancos descartáveis. Os processos e listeners do ensaio foram encerrados, incluindo o servidor iniciado para verificar o reinício. Os diretórios temporários foram removidos após preservar as capturas.
- A primeira cópia de cache para `/tmp` encheu o `tmpfs` de 5,9 GiB e retornou `No space left on device`. Foram removidos 3,2 GiB da cópia temporária incompleta. O worker pré-E1 compilou usando o disco do worktree. A colisão de cache gerada por recompilar duas revisões em `target/debug` exigiu remover somente 85,1 MiB de artefatos de `module-esocial` no perfil dev, após verificar o caminho e o dry-run. O conjunto final ainda tinha cerca de 629 MiB de referências, logs e artefatos temporários, removidos ao encerrar. O `tmpfs` ficou com 3,6 GiB livres.
- A primeira integração de ingestão identificou a ausência do provisionamento padrão do papel worker no cluster descartável. A repetição usou o `deploy/db-worker-grants.sql` existente e passou. O build de release da versão anterior à correção visual foi interrompido. A compilação e os testes de release concluídos usaram o código corrigido.
- As próximas validações devem reservar espaço também no `tmpfs` e separar os artefatos de revisões diferentes. A compilação otimizada concluída foi preservada em `target/release` com os assets correspondentes.

SHA-256 do par de release ensaiado:

~~~text
2eaaf3d7189f0ea1d2f68fa63ec3db21b30c1cc1cb73b5b659efa3af91acc998  platform-web
565f8c71fe9e10f06a82c0f6947ee8473249c67984023857c8f90cf88ae42618  platform-web.css
d99d2d2226a14332e86210aeeccc97f9e90666f492059c5e1a6236775fb69f1c  platform-web.js
10a86088cfb7628e1f7b2da47573c949c56d458698006077faaef7f68761f362  platform-web.wasm
~~~

**Situação:** aguardar aceite humano da correção E3.1 antes de E4.
