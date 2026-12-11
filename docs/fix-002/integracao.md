# FIX-002 — Relatório de integração da base

A branch local `fix-002-base` descende de `001481b74e43987563b13dd212cbc5c37c6ed5d5`, no worktree `/home/dev/projects/platform-bootstrap-fix-002`. A revisão de código validada está registrada abaixo. A integração usa a Consulta e a autorização do FIX-001 com a apresentação e os diagnósticos do trabalho local. O uso permanece em desenvolvimento. E1 segue sujeito a autorização própria. [Plano aprovado](etapa-0.1.md)

## O que foi integrado

A interface mantém o seletor e o escopo empresarial compartilhados. A apresentação recebe opções de competência e valores formatados do servidor, mantém a consulta aplicada separada do rascunho e invalida respostas em trânsito na troca de empresa. A projeção formatada e a consulta decimal usam o mesmo carregador autenticado e o mesmo cálculo. A rota anterior, o máximo de 60 competências, o contexto em `?empresa=`, permissões e semáforos permanecem com os contratos anteriores.

`/periodos` e `/tela` exigem `payroll.read` para a empresa informada. Exportar exige `payroll.export`, com revalidação da sessão/empresa dentro da transação e registro de auditoria antes do envio. A antiga taxa fracionária foi preservada. A projeção e o download aceitam percentual textual com vírgula ou ponto. Enviar ambos os formatos simultaneamente retorna 400. A planilha antiga sem taxa explícita mantém seu JSON aplicado e efetiva os 4,5% do perfil de referência no cálculo. Taxa explícita zero continua zero.

## Resolução dos conflitos e das colisões

| Caminho | Resolução executada |
|---|---|
| `README.md` | Integração do atalho para o guia no trecho existente de Consulta. Mantidas as instruções de ambiente, rede e segurança. |
| `src/consultation_http.rs` | Roteamento e DTO incorporados dentro da fronteira autenticada. Carregador comum para relatório exato e visual. Períodos derivados do mesmo helper. Exportação mantém limites, snapshot e guarda. |
| `src/consultation_page.rs` | DTO, filtros aplicados e formatação local portados. Preservados `WorkingCompany`, permissão de baixar, link autorizado de rubricas, validação de período, controles acessíveis e proteção de resposta obsoleta. |
| `src/lib.rs` | Registro só do DTO novo, mantendo módulos do FIX-001. |
| `src/consultation_http/workbook_check.rs` | Agregador modular mantido. O comando de comparação foi ligado aos validadores já existentes em `private.rs`. A análise de evidências permanece no módulo de origem. |
| `src/consultation_http/workbook_check/workbook_summary.rs` | O arquivo histórico segue substituído por `reference.rs`, `export.rs`, `layout.rs`, `model.rs` e casos de mutação. O formato largo de rubricas e o formato de exportação são verificados contra o mesmo modelo. Cobertura, zero e ausência conservam as condições estritas do verificador modular. |
| Colisão em `src/consultation_http/workbook_check/source_audit.rs` | Preservada a restrição por empregador, ambiente e autoridade. Diagnósticos de vínculo passam para achados detalhados com locadores de fonte só quando solicitados. O teste sintético independente usa o mesmo comparador de publicação. |
| Colisão em `docs/esocial-reference-audit.md` | Um único guia reúne período, percentuais, interpretação de cobertura e validadores independentes, com diagnóstico detalhado optativo e privado. |

`AGENTS.md` recebeu o diff de recursos aprovado. O cálculo apenas tornou reutilizável `effective_rate`, com os mesmos operandos e arredondamentos. As duas novas responsabilidades de estrutura de resposta e formatação ficaram respectivamente em `consultation_view.rs` e `presentation.rs`. `private.rs` coordena verificações. O modelo financeiro e a aritmética permanecem em seus módulos próprios. Para o verificador, foi mantida a tolerância estrita anterior em vez de aceitar equivalência adicional de 15 dígitos nos comparadores normativos. A comparação dupla de planilhas requer o ZIP e a especificação revisada na entrada privada, inclusive quando a execução dispensa o banco. Os comandos anteriores do FIX-001 continuam disponíveis.

## Inventário da entrega

| Arquivos | Alteração |
|---|---|
| `AGENTS.md` | Modificado com as regras vigentes de ambiente e recursos. |
| `README.md`, `docs/esocial-reference-audit.md` | Modificados com instruções da Consulta e comparação. |
| `docs/fix-002/etapa-0.md`, `docs/fix-002/etapa-0.1.md`, `docs/fix-002/integracao.md` | Criados na nova branch como registro de auditoria, plano e resultado da integração. |
| `crates/module-esocial/src/consultation/calculate.rs` | Modificado para expor a resolução já existente da taxa efetiva. |
| `src/auth/policy.rs`, `src/consultation_http.rs` | Modificados para projeção de Consulta e autorização exata do alvo. |
| `src/consultation_http/presentation.rs`, `src/consultation_view.rs` | Criados para formatar no servidor e transportar a projeção ao navegador. |
| `src/consultation_period.rs`, `src/consultation_page.rs`, `src/lib.rs` | Modificados para reutilizar os presets, manter o contexto e registrar os DTOs. |
| `src/consultation_http/workbook_check/private.rs`, `src/consultation_http/workbook_check/source_audit.rs` | Modificados para preservar a comparação independente e adicionar o diagnóstico. |
| `src/consultation_http/workbook_check/source_audit/tests.rs` | Criado para testar o XML sintético retido e a publicação efetiva no PostgreSQL. |
| `scripts/test-auth-browser.mjs` | Modificado para disponibilizar o teste opcional de paridade no Chromium. |
| `scripts/test-fix002-consultation.mjs`, `scripts/compare-fix002-consultation.py` | Criados para exercitar a Consulta autenticada, o escopo, revogação, paridade e capturas. |
| `docs/fix-002/capturas/` | Capturas fictícias vinculadas na seção visual. |

A integração não removeu ou renomeou arquivos da base. As 18 migrações foram mantidas byte a byte. O esquema e os privilégios aplicados pela base continuam os mesmos.

## Paridade e evidência de segurança

O Chromium executou a mesma folha fictícia nas duas revisões com taxa de referência, taxa zero, taxa fracionária de alta precisão e divisor por meses transcorridos. Os quatro JSONs foram byte a byte iguais. O comparador conferiu cada entrada do pacote XLSX e permitiu apenas diferenças nos campos de compilação e horários de geração do arquivo. Células, fórmulas, valores e metadados da consulta aplicada ficaram equivalentes. O percentual textual de alta precisão gerou a mesma planilha que a fração correspondente. A fixture distinguiu trabalhador com valor zero, trabalhador sem movimento e competência sem folha efetiva.

Uma conta Leitor consultou sua empresa, perdeu acesso às novas rotas com outra empresa no corpo mesmo mantendo a sua como contexto, e recebeu 403 na exportação. Um Operador iniciou exportação e ficou bloqueado no guarda transacional. A revogação da concessão antes da soltura do guarda levou a 403, sem arquivo e sem novo evento de auditoria de sucesso. Sessão, moldura e rotas preexistentes foram exercitadas pelos roteiros originais do FIX-001.

## Evidência visual

As imagens foram inspecionadas após o build final. O formulário e o cabeçalho conservam a moldura e a seleção da Aurora Fictícia. No detalhe, junho contém a rubrica informada, julho apresenta ausência de remuneração efetiva e agosto evidencia horas parciais. As três larguras permaneceram dentro da janela. A tabela de detalhe continua rolável, com os títulos de algumas colunas estreitas quebrados em telas menores. Os rótulos de mês dos campos nativos acompanham o idioma do Chromium usado nos testes.

| Tela | 1920×1080 | 1366×768 | 390×844 |
|---|---|---|---|
| Consulta aplicada | [Imagem](capturas/consulta-aplicada-1920x1080.png) | [Imagem](capturas/consulta-aplicada-1366x768.png) | [Imagem](capturas/consulta-aplicada-390x844.png) |
| Detalhe do trabalhador fictício | [Imagem](capturas/consulta-detalhe-1920x1080.png) | [Imagem](capturas/consulta-detalhe-1366x768.png) | [Imagem](capturas/consulta-detalhe-390x844.png) |

O comparador `scripts/compare-fix002-consultation.py DIRETORIO_DE_EVIDENCIA` usa os arquivos emitidos pelo roteiro Node/Chromium nas modalidades `FIX002_CONSULTATION=baseline` e `FIX002_CONSULTATION=integrated`. Cada modalidade requer sua própria base descartável inicializada com o bootstrap. Os artefatos binários e os logs brutos residiram na área temporária de validação. O Git contém somente o roteiro, os relatórios e as capturas fictícias.

## Retorno e pendências

O retorno do candidato pode usar o par conhecido do FIX-001 de `001481b` em ambiente descartável, ou reverter os commits de integração na branch de trabalho após decisão do proprietário. Não há migração própria do FIX-002 para desfazer. Use binário e assets da mesma revisão. Os manifestos de origem e os checksums de migração são o controle de preservação.

A equivalência numérica foi verificada com entradas fictícias. A referência canônica e os artefatos reais continuam dependentes de validação separada autorizada. A comparação sem banco do comando privado usa a especificação e o arquivo-fonte, diferentemente do atalho local anterior de dois XLSX sem esses insumos. A tolerância normativa mais estrita do FIX-001 foi mantida. O aviso de compilação WASM para o helper de presets se refere a uma função usada pelo servidor.

Este relatório e os commits ficam na branch local `fix-002-base`. O aceite do proprietário permanece pendente. O banco ativo, a instalação e os serviços ativos foram preservados. E1 permanece fora da entrega.

## Execução da matriz de validação

A revisão final de código e testes é `654be1b0221d005d286f8a9bf87b6839a92a7771`. Os commits anteriores separam a base documental (`81fd6bd`), a Consulta (`7903561`), os verificadores e testes (`589fffa`) e a prova de resposta obsoleta (`8373d1f`). O commit de entrega acrescenta relatório e capturas à mesma revisão de código. O executável de teste usou o identificador `fix002-integration`.

| Critério | Esperado | Observado | Estado |
|---|---|---|---|
| Integridade | Origens, índices, arquivos locais, dependências e migrações preservados. | Comparados manifesto SHA-256 dos 14 caminhos de origem, diff binário e status de `main`, HEAD e índices dos dois worktrees. FIX-001 permaneceu limpo em `001481b`. O diff do candidato em migrações, deploy e dependências está vazio. | Passou |
| Build e formatação | Nativo e WASM funcionam em um par compatível. | `cargo fmt --all -- --check`, `git diff --check`, sintaxe dos roteiros e `cargo leptos build --cargo-frozen`. `scripts/verify.sh` também concluiu o check WASM. | Passou |
| Testes padrão | Verificadores e casos novos rodam sem perda das provas anteriores. | `scripts/verify.sh`: 42 testes do módulo eSocial, 39 unitários da plataforma e 7 testes HTTP eSocial aprovados. O script verificou a presença das garantias G2/G3. | Passou |
| Planilhas com segundo motor | Fórmulas válidas coincidem sem caches antigos, e alterações fictícias são detectadas. | LibreOffice recalculou 287 fórmulas por exportação, nos modos inclusivo e transcorrido, e 266 na referência. Zero diferenças válidas. Controles corrompidos deram 18, 18 e 16 diferenças. | Passou |
| Origem versus publicação | Dados efetivos reproduzem fonte sintética retida. | `compares_fictional_retained_source_with_worker_publication`: 1 documento, 1 evento efetivo e 6 itens normalizados. Detectou alteração fictícia de R$ 0,01 após primeiro confronto sem diferenças. | Passou |
| Migrações e papéis | Bases nova e atualizadas preservam dados e limites. | Base em 0010 sintetizada com os 10 SQL e respectivos checksums, atualizada para 0018 pelo executável. Os extratos de empresa, vínculo, itens e hashes anteriores coincidiram. Os logins web/worker continuaram sem privilégios elevados nem autorização para aprovar publicação. Uma segunda base, iniciada pelo artefato 0017, passou pelo fluxo Chromium após a atualização. | Passou |
| Consulta e HTTP | Clientes anteriores preservam valores e o novo DTO apresenta os mesmos resultados. | Quatro pares de JSON e XLSX comparados. A interface do Chromium aplicou ano, percentual textual e perfil. Cobertura mensal, detalhe, limite de 60 competências, taxa zero e formato simultâneo foram conferidos. A resposta pendente da empresa anterior foi descartada após mudar a seleção. | Passou |
| Autorização de Consulta e exportação | Exigir empresa e permissão, inclusive na guarda final. | Leitor recebeu 403 para o alvo forjado nas rotas decimal, períodos, competências e tela com outra empresa no contexto. CSRF inválido e XLSX de Leitor recusados. Revogação no guarda transacional impediu entrega do XLSX e escrita de auditoria de sucesso. | Passou |
| Identidade e reinício | Preservar onboarding, papéis e moldura do FIX-001. | Chromium em dois perfis, contas sem empresa, administrador global, empresa futura, perfil misto, revogação e atalho por teclado. Onboarding aprovado em base nova e migrada de 0017, incluindo reinício. A regressão legada conferiu também expiração, recuperação, concorrência e rollback. | Passou |
| PostgreSQL e publicação | Preservar operações e fronteiras do worker. | `consultation_http`, `registry_http`, `workspace_http`, `ingest_jobs`, `auth_transactions` (2), `admin_bootstrap` e os optativos de expiração de catálogo e limite concorrente de conta passaram. Confirmaram que o trabalho não aprovado aguarda e o aprovado publica apenas no caminho do worker. | Passou |
| Inspeção visual | Ver tela e detalhe nas três larguras. | Seis PNGs reais da aplicação autenticada. Foram observados o contexto, resultados com falta de evidência e os controles de exportação/detalhe. | Passou |
| Validação com arquivos privados, release e implantação | Somente em autorização/etapa própria. | A validação executou builds de desenvolvimento. Nenhum dado privado entrou nos testes. Release de implantação e serviços ativos ficaram fora do escopo. | Não executado |

Na execução inicial, o teste integrado do verificador tentou aguardar uma função transformada em entrada síncrona pela macro de teste. A extração de `verify_publication` corrigiu o erro, e a execução final de `scripts/verify.sh` passou. A primeira captura de referência esperou o resultado antes de os campos reagirem ao período. A separação entre aplicar os filtros e submeter o formulário permitiu validar as duas versões no navegador. Nenhuma falha ficou em aberto na matriz sintética.

## Gestão de recursos e encerramento

| Item | Registro |
|---|---|
| Revisão e worktree | `fix-002-base` em `/home/dev/projects/platform-bootstrap-fix-002`, a partir de `001481b74e43987563b13dd212cbc5c37c6ed5d5`. A revisão de código testada é `654be1b0221d005d286f8a9bf87b6839a92a7771`. |
| Espaço e memória | 104 GiB disponíveis antes e 100 GiB após a execução e a limpeza. Inodes em 4% antes e depois. Memória disponível de aproximadamente 10 GiB nas duas medições. |
| Artefatos de compilação | 4,4 GiB no `target/` isolado, incluindo 3,6 GiB em `debug/`, 644 MiB em `front/`, 114 MiB no destino do check WASM e 32 MiB em `site/`. O par de desenvolvimento foi preservado para o aceite. |
| Temporários | Cluster PostgreSQL descartável com 16 bases UTF8 dentro de `/tmp/fix002-integration`. O mesmo diretório manteve perfis Chromium, TLS local, objetos fictícios, manifestos e logs. |
| Processos | PostgreSQL só em socket Unix na porta 56582. Web e Chromium em loopback nas portas 18682 e 18683. As suítes exercitaram o worker com login dedicado. Servidores, navegadores, worker de teste e cluster foram encerrados. O socket e os listeners temporários foram conferidos. |
| Limpeza e evidência | A árvore verificada foi removida após encerrar seus processos, recuperando cerca de 292 MiB. Seis PNGs fictícios, cerca de 756 KiB, foram mantidos no repositório. Caches e arquivos do proprietário foram preservados. |
| Limitações e manutenção | A execução não encontrou falta de disco ou memória. Preserve o par local até o aceite. Limpeza ampla de caches e binários exige revisão e autorização do proprietário. |
