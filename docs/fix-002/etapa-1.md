# FIX-002 E1 — Evidência documental de afastamentos

Branch `fix-002-base`, worktree `/home/dev/projects/platform-bootstrap-fix-002`, a partir de `7a23e14da8d9c6d573d96428e4d70b808335c874`. A revisão integrada anterior foi `654be1b0221d005d286f8a9bf87b6839a92a7771`. A revisão de código e testes validada é `2ee06017ab70a481ff8f4ac8eb34eea34a8d82fd`. A entrega está restrita à E1 aprovada em [Etapa 0](etapa-0.md).

## Fluxos e arquitetura

Antes, o histórico oferecia o reprocessamento da importação e a recuperação de cadastro. O processamento cadastral abrangia admissão, alterações e desligamento. Os S-2230 presentes nesses arquivos podiam continuar no armazenamento retido sem fatos de afastamento disponíveis no cadastro.

Após atualizar a aplicação e o worker, um Administrador com manutenção e acesso ao escopo completo da importação abre **eSocial → Histórico**, localiza a origem concluída e seleciona **Recuperar afastamentos**. A linha **Recuperação de afastamentos** informa o estado e o resumo, com acesso às pendências cabíveis. Origens indisponíveis ou fora do escopo seguem os bloqueios já existentes. A importação ordinária passa a reconhecer S-2230 quando executada pelo worker atualizado.

- O parser cadastral registra a autoridade, a identidade disponível do trabalhador e do vínculo, o ID, os recibos, o motivo, as datas declaradas, o período aquisitivo, o namespace do leiaute e a versão de interpretação. A trilha usa o hash do XML, a primeira importação que observou o fato e sua origem retida. O fim informado é inclusivo. O período aquisitivo conserva as datas escritas no documento. A estrutura de início, término e vínculo foi conferida nas versões 2.5, S-1.2 e S-1.3. [Leiaute oficial 2.5](https://www.gov.br/esocial/pt-br/documentacao-tecnica/manuais/leiautes-do-esocial-v2-5-nt-19-2020.pdf#page=102) · [Leiaute oficial S-1.2](https://www.gov.br/esocial/pt-br/documentacao-tecnica/leiautes-esocial-v-1-2-versao-s-1-2-nt-05-2024/index.html) · [Leiaute oficial S-1.3](https://www.gov.br/esocial/pt-br/documentacao-tecnica/leiautes-esocial-versao-s-1-3-nt-08-2026/index.html/view) · [Manual de Orientação, S-2230](https://www.gov.br/esocial/pt-br/documentacao-tecnica/manuais/mos-s-1-3-consolidada-ate-a-no-s-1-3-08-2026.pdf#page=252)
- O reconciliador de recibos já usado pelo cadastro resolve a efetividade documental por empregador, ambiente e família do evento. Retificações exigem predecessor compatível com a identidade e o tipo de informação (início, término ou intervalo). Exclusões S-3000 dirigidas a S-2230 participam da mesma cadeia. A ordem do arquivo, do ID e da chegada são dispensáveis para essa decisão.
- A projeção associa o fato efetivo de produção por empresa, CPF e matrícula cadastrada. Início isolado pode permanecer aberto. Término isolado exige um início cronologicamente compatível e inequívoco. Falta de correspondência, sobreposições, matrículas não resolvidas e múltiplos términos candidatos ao mesmo início ficam em pendência. Categorias sem matrícula permanecem na evidência documental aguardando identificação compatível no cadastro.
- O endpoint de leitura `GET /api/esocial/afastamentos/evidencia?empresa=…&vinculo=…&competencia=AAAA-MM` exige sessão e `payroll.read` na empresa do vínculo. Retorna interseção com o mês, referências de origem e pendências documentais. O resultado da remuneração é independente e pode indicar valor publicado diferente de zero, zero explícito, vínculo sem remuneração publicada na competência coberta, competência sem informação ou evidência insuficiente/conflitante. Uma competência com férias pode ter remuneração publicada.
- A recuperação reutiliza a origem gerenciada e o mesmo pipeline de ingestão cadastral e de publicação. O contrato `esocial.absence-backfill-v1` é reivindicado apenas pelo worker atualizado e filtra S-2230 e S-3000 correspondente. São verificadas origem, tamanho e SHA-256, além da permissão de publicação já existente. O pedido autorizado e o trabalho são gravados juntos, com auditoria `absence_backfill`. A exclusividade de origem e os locks existentes protegem solicitações concorrentes. Após interrupção, o worker pode retomar com revalidação e republicação atômica. O job histórico publica somente dados cadastrais de afastamento.
- A migração `0019_esocial_absence_evidence.sql` cria `esocial.absence_periods`, com chaves para vínculo e documentos, unicidade, consistência do término e índice por vínculo e data. A escrita usa o guardião de publicação anterior. `platform_app` recebe leitura da projeção. O worker dedicado recebe leitura, inserção e exclusão na nova tabela. Aplicação, Administrador e worker conservam as fronteiras dos papéis PostgreSQL, sem privilégios de proprietário ou superusuário.

## Inventário de arquivos

| Arquivo | Alteração |
|---|---|
| `crates/module-esocial/src/cadastral.rs` | Inclui a família S-2230 no parser e no reconciliador cadastral. |
| `crates/module-esocial/src/cadastral/absence.rs` | Novo módulo de dados, parser e pareamento de afastamentos. |
| `crates/module-esocial/src/ingestion.rs` | Modos de leitura da origem compartilhada, com filtro para a recuperação E1. |
| `crates/module-esocial/src/import_model.rs` | Sinal de recuperação de afastamentos no histórico, com valor padrão para DTO anterior. |
| `migrations/0019_esocial_absence_evidence.sql` | Acrescenta projeção, restrições, índice e privilégios restritos. |
| `deploy/db-worker-grants.sql` | Contempla a projeção quando o worker é provisionado depois da migração. |
| `src/ingest_jobs/cadastral_store.rs` | Isola a reconciliação documental dentro da publicação cadastral compartilhada. |
| `src/ingest_jobs/cadastral_store/absences.rs` | Novo armazenamento da projeção e das pendências de vínculo. |
| `src/ingest_jobs/worker.rs` | Despacha o modo do contrato antes da leitura e reutiliza o verificador de origem. |
| `src/ingest_jobs/storage.rs` | Adapta chamada de teste à assinatura do indexador. |
| `src/ingest_jobs/repository.rs` | Contrato de fila, admissão, histórico, auditoria e proteção contra publicação financeira. |
| `src/ingest_jobs/http.rs` | Rota de recuperação integrada ao fluxo autorizado existente. |
| `src/absence_http.rs` | Rota de evidência, competência validada e autorização empresarial. |
| `src/absence_http/repository.rs` | Parâmetros e leitura da evidência persistida. |
| `src/absence_http/evidence.sql` | Projeção mensal de proveniência, afastamento e cobertura de remuneração. |
| `src/auth/policy.rs` | Política de acesso à nova rota. |
| `src/lib.rs`, `src/main.rs` | Registram o módulo e a rota Axum. |
| `src/ingest_page.rs` | Ação e rótulo de recuperação no histórico existente. |
| `src/pending_page.rs` | Motivos de pendência em português. |
| `style/main.css` | Mantém a tabela de processamentos legível na rolagem interna e separa os links das pendências. |
| `tests/absence_e1.rs`, `tests/support/absence.rs` | Teste de integração e XML/ZIP sintéticos gerados em memória. |
| `docs/fix-002/etapa-1.md` | Relatório de implementação e aceite. |
| `docs/fix-002/capturas-e1/historico-1920x1080.png`, `historico-1366x768.png`, `historico-390x844.png` | Histórico em três resoluções. |
| `docs/fix-002/capturas-e1/historico-contexto-390x844.png`, `historico-recuperado-1366x768.png`, `pendencias-1366x768.png` | Moldura móvel, resultado depois da ação e pendências persistidas. |

## Limitações e decisões

A projeção confirma intervalos para vínculos com identidade cadastral resolvida. Eventos de outros ambientes ficam na trilha, com segregação por autoridade. O estado de remuneração reflete a evidência publicada disponível e independe de S-1299/S-1298 como prova de cobertura. A classificação de motivo permanece documental. A recuperação atua por origem retida visível no histórico e respeita os limites de ingestão existentes. Sem uma origem retida íntegra, o fluxo apresenta a indisponibilidade. O indexador existente exige XML bem-formado e identificador de evento para reconhecer o documento. A leitura detalhada é fornecida pela API nesta etapa. A interface reaproveita Histórico e Pendências.

A recuperação histórica foi exposta como ação específica em vez de ampliar o significado do botão anterior de cadastro. O contrato separado mantém compatibilidade com workers anteriores e distingue as duas auditorias. Férias, exclusões de competências e médias não foram calculadas. A certificação por conjunto de documentos reais depende de autorização posterior.

## Implantação e rollback

Preparar o par nativo e WASM de uma única revisão com `cargo leptos build --release --cargo-frozen` e atribuir o identificador de revisão pelo processo existente. Preservar antes da troca o binário e os assets do par anterior. No ambiente autorizado, o proprietário do banco executa o novo `platform-web --migrate` com a conexão de proprietário. Conferir `0019` em `_sqlx_migrations`, os grants limitados e a integridade de 0001–0018. Para worker criado posteriormente, aplicar também o script existente `deploy/db-worker-grants.sql` com o proprietário. Drenar e substituir o worker anterior antes de iniciar a publicação com E1. Atualizar a aplicação, checar o identificador do par em execução e a prontidão do processador, e liberar recuperações com autorização explícita.

Para reverter a interface, suspender novas solicitações E1 e restaurar em conjunto o binário web e os assets da base aprovada. Manter o worker E1, a migração, o histórico, a auditoria e a projeção. O reconciliador da versão anterior não desserializa o tipo documental S-2230 já persistido. A reversão conjunta do worker é segura antes da primeira publicação S-2230. O proprietário pode verificar essa condição com `SELECT EXISTS (SELECT 1 FROM esocial.cadastral_events WHERE evidence->>'event'='absence')`. Se o resultado for verdadeiro e também houver necessidade de retirar o worker E1, pausar a publicação e manter a fila e os dados para retomada com um worker compatível. Sem worker compatível, trabalhos E1 ficam pendentes. A migração 0019 é aditiva e não tem passo destrutivo de downgrade.

## Evidências de validação

O ensaio comparativo publica os ZIPs sintéticos com o executável da base e executa a E1 sobre os objetos já retidos. O extrato antes e depois inclui hashes e metadados de documentos e origens financeiras, eventos, itens com quantidades, valores e rubricas, decisões, dependências, vínculos e remuneração efetiva. A comparação usa o JSON integral da Consulta e as células e fórmulas de todas as abas do XLSX. A data de geração e a identificação do aplicativo na aba informativa são os únicos campos variáveis excluídos do comparador de células.

| Critério | Resultado esperado | Observação | Estado |
|---|---|---|---|
| Formatação e builds | Revisão nativa e WASM formatada e compilável. | `cargo fmt --all -- --check`, `git diff --check`, `cargo leptos build --cargo-frozen` e check WASM do verificador. | Passou |
| Migração e publicação | Aplicar 0019 em bases novas e legadas com 0001–0018 preservadas. | Migrações do Git sem diferenças em 0001–0018. Bases descartáveis novas e atualizadas aplicaram 0019. O teste transacional da base confirmou que o worker continua sem permissão de aprovação, proprietário ou superusuário. | Passou |
| Férias e retificações | Preservar início e fim inclusivo em duas competências e a origem de cada documento. | O intervalo final de 26/01 a 10/02 apareceu em janeiro e fevereiro. O teste conferiu datas aquisitivas, IDs, versão do processamento e origem. O início e o fim retificados chegaram antes dos originais e as decisões convergiram. | Passou |
| Evidência incompleta e exclusão | Encontrar início aberto, reter ambiguidades e retirar o intervalo excluído. | Foram observados afastamento aberto, término órfão, inícios concorrentes, términos concorrentes e exclusão por S-3000. Somente os períodos com vínculo e bordas inequívocos permaneceram na projeção. | Passou |
| Vínculo, empregador e ambiente | Identidades distintas permanecem segregadas mesmo com CPF, ID ou recibo iguais. | Quatro períodos confirmados em três vínculos. O evento de ambiente restrito permaneceu no registro documental e não projetou ausência de produção. | Passou |
| Cobertura | Distinguir remuneração existente, zero explícito, vínculo sem remuneração publicada e mês sem informação. | O teste comparou esses quatro estados. Em Chromium, um recibo de retificação pendente retornou evidência insuficiente. A API também sinalizou afastamento sem início e fronteiras conflitantes. | Passou |
| Recuperação, repetição e concorrência | Reutilizar a origem retida e impedir execução paralela duplicada. | Dois pedidos pela mesma origem retornaram 202 e 409. A repetição concluída estabilizou nos mesmos quatro intervalos e referências, sem duplicar documentos. Quatro solicitações admitidas no cenário apareceram na auditoria. | Passou |
| Versão e reinício | O binário anterior ignora o contrato E1. O atual pode retomar após interrupção. | O worker da base deixou o pedido em fila com zero tentativas. O worker E1 foi interrompido após escrever o staging e antes de publicar. Reiniciou e concluiu na segunda tentativa, com zero períodos parciais antes da confirmação. | Passou |
| Origem indisponível e integridade | Recusar fonte ausente ou hash divergente. | Origem ausente retornou 409. A troca por bytes do mesmo tamanho foi detectada no worker e registrou `source_changed`. | Passou |
| Autorização E1 | Exigir acesso à origem inteira para recuperar e escopo à empresa e vínculo para leitura. | Revogar escopo global impediu a recuperação com 403. O mesmo usuário continuou com a empresa 1 e teve o acesso direto a vínculo da empresa 2 recusado com 403. | Passou |
| Preservação financeira | Nenhuma alteração entre os extratos antes e depois, na resposta HTTP e no conteúdo financeiro XLSX. | Igualdade integral verificada nos registros descritos, nos bytes do JSON e nas células e fórmulas do XLSX. | Passou |
| Regressões financeiras e de autorização | Manter suíte padrão, publicação autorizada, concorrência, expiração e cálculo por segundo motor. | 42 testes eSocial, 39 unitários da plataforma e 7 HTTP eSocial. PostgreSQL executou `registry_http`, `consultation_http`, `workspace_http`, `ingest_jobs`, `admin_bootstrap`, os dois testes `auth_transactions`, expiração no lock do catálogo e limite concorrente de contas. A auditoria da origem comparou um evento com seis itens e detectou desvio fictício de R$ 0,01. O LibreOffice recalculou 287 fórmulas em cada exportação e 266 na referência, com zero diferenças válidas. | Passou |
| Chromium E1 | Operar o controle real, observar o estado depois do reload e inspecionar as três resoluções. | Sessão HTTPS autenticada, click no Histórico, confirmação de agendamento, registro em PostgreSQL, execução pelo worker, recarga e leitura de S-2230. Pendências exibiram os motivos do término isolado e da sobreposição. | Passou |
| Regressão autenticada da Consulta | Manter as taxas, os escopos, o contexto de empresa e a última verificação de exportação. | Chromium executou o roteiro integrado com taxa padrão, zero, precisão decimal e percentual textual. O usuário leitor recebeu 403 para empresa externa e XLSX. Revogação durante a exportação impediu a entrega. Uma resposta tardia da empresa anterior foi descartada. | Passou |
| Regressão autenticada de onboarding | Preservar conta e empresa em qualquer ordem, perfis mistos e reinício. | O roteiro da Etapa 2 concluiu em base nova (conta primeiro) e atualizada de 0018 (empresa primeiro). A espera explícita pelo carregamento de Pendências evitou uma corrida na verificação do layout. | Passou |
| Dados privados, release e instalação | Exercícios posteriores ou autorização separada. | Validação feita com builds de desenvolvimento e fixtures sintéticas. | Não executado |

O build de desenvolvimento do Cargo Leptos e o `cargo test` usam flags distintos de representação dos componentes. Na primeira execução Chromium, o `cargo test` havia substituído o binário no caminho esperado pelo build web e a hidratação falhou. Foi gerado e preservado um par correspondente para repetir a verificação.

### Capturas inspecionadas

- Histórico em [1920 × 1080](capturas-e1/historico-1920x1080.png), [1366 × 768](capturas-e1/historico-1366x768.png) e [390 × 844](capturas-e1/historico-390x844.png), com [contexto móvel](capturas-e1/historico-contexto-390x844.png).
- [Histórico após a recuperação](capturas-e1/historico-recuperado-1366x768.png) e [pendências documentais](capturas-e1/pendencias-1366x768.png).

A moldura manteve a largura do viewport. A coluna da ação permaneceu alcançável pela rolagem horizontal da tabela no viewport de 390 px. Foi mantida largura suficiente para leitura dos cabeçalhos e das situações dentro da tabela rolável.

Para repetir o ensaio E1, criar `absence_e1_test` em uma instância PostgreSQL descartável, aplicar 0001–0018 com o executável de origem e 0019 com o executável E1. Configurar `E1_TEST_OWNER`, `E1_TEST_WEB` e `E1_TEST_WORKER` para os três papéis nesse banco. Apontar `E1_BASELINE_BINARY` para o executável da revisão de origem e `ESOCIAL_STORAGE_DIR` para um subdiretório privado e descartável de `/tmp/fix002-e1/`. Executar `cargo test --locked --features ssr --test absence_e1 -- --ignored --test-threads=1`. O teste fabrica as fontes e simula a aprovação por proprietário no banco isolado. O roteiro padrão complementar é `scripts/verify.sh`.

## Gestão de recursos e encerramento

| Item | Registro |
|---|---|
| Worktrees de origem | `main` ficou em `2b9e3d145f44de8de1c31944247c046b41c0b7fe`, incluindo suas 14 entradas locais de status. FIX-001 ficou limpo em `001481b74e43987563b13dd212cbc5c37c6ed5d5`. |
| Disco, inodes e memória | Aproximadamente 100 GiB livres, 4% de inodes usados e 10 GiB de memória disponível antes e depois. Foram usados builds sem compilação incremental e com dois trabalhos Cargo simultâneos. |
| Artefatos mantidos | Cerca de 4,6 GiB no `target/` do worktree, com 3,9 GiB em `debug/`, 644 MiB em `front/`, 114 MiB no destino WASM e 32 MiB em `site/`. O binário web ao final é idêntico ao utilizado nas capturas E1. |
| Ambientes descartáveis | Um cluster PostgreSQL 17 UTF-8 em socket privado e 13 bancos de teste usados na execução, com recriações para repetição dos casos. Armazenamento de importação isolado, perfis Chromium e binários de comparação em `/tmp/fix002-e1`; armazenamento do auditor de origem em `/tmp/fix002-integration`. |
| Ciclo de processos | Encerrados os servidores HTTPS, sessões Chromium, workers e PostgreSQL iniciados pela validação, incluindo a interrupção intencional do cenário de recuperação. As portas de teste 18692, 18693 e 56592 ficaram sem listeners. |
| Limpeza | Os dois caminhos temporários identificados foram removidos após a verificação de identidade, ausência de worktrees e preservação das seis capturas. Aproximadamente 680 MiB recuperados. O banco ativo, os arquivos reais e os serviços instalados permaneceram fora da execução. |
| Limitações de ambiente | Sem falha de disco ou memória. O check WASM manteve o aviso anterior sobre o helper de período usado pelo servidor. O binário do teste padrão e os assets de desenvolvimento foram sincronizados ao final com Cargo Leptos. |
| Manutenção | Usar o par gerado por `cargo leptos build` para verificações de navegador depois de comandos Cargo que possam substituir o binário de desenvolvimento. Conservar o layout de worktrees e evidências permanentes fora de destinos de compilação. |

A revisão e as evidências ficam em commits locais. O aceite funcional pelo proprietário permanece pendente.

## Aceite após implantação

O proprietário aprovou a entrega `824cf96` após aplicar a migração 0019 e validar com dados reais. Duas recuperações terminaram na primeira tentativa e foram projetados 11 períodos. Um afastamento de férias de 05/05/2025 a 03/06/2025 foi reconciliado entre dois ZIPs. A identidade do vínculo e os hashes foram conferidos pelo proprietário contra os XMLs originais.

A comparação das seis abas do XLSX anterior e posterior à implantação confirmou 738 fórmulas idênticas e igualdade dos valores e resultados armazenados. As diferenças se limitaram aos metadados de geração e versão. O registro de aceite usa contagens e conclusões sanitizadas.
