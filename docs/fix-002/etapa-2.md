# FIX-002 E2 — Períodos e elegibilidade por competência

Branch `fix-002-base`, worktree `/home/dev/projects/platform-bootstrap-fix-002`, a partir de `824cf96`. A revisão do código e dos testes é `21a9a4698d86203514ed80ffad47274a3c6e80cc`. O proprietário aprovou a [E1](etapa-1.md#aceite-após-implantação) e autorizou esta entrega de acordo com [o plano da Etapa 0](etapa-0.md#sequência-de-implementação-proposta).

## Escopo e fluxo

Na E1, o Histórico passou a recuperar afastamentos e a API documental informou a cobertura de remuneração de uma competência por vínculo. A E2 combina essa evidência com datas do vínculo e uma janela de cálculo diária. A Consulta de horas extras continua no fluxo anterior. O plano reserva a tela de Médias da folha para a entrega E3.

A revisão E2 é somente leitura. Um consumidor autenticado informa empresa, vínculo, data de referência, início e fim da janela de cálculo e a política `revisao_documental_v1` em `GET /api/esocial/medias/periodos`. Um vínculo é selecionado por solicitação. O servidor exige `payroll.read` na empresa solicitada e confere se o vínculo pertence à mesma empresa. A vigência, os estados mensais e a evidência da referência são lidos em um snapshot PostgreSQL, com nova verificação de acesso antes da resposta.

O motor devolve três períodos independentes.

- **Gozo** usa a evidência efetiva de férias que contém a referência. Um afastamento aberto pode ser mostrado na data exata de início, com fim desconhecido. Múltiplos candidatos ou ausência de evidência deixam a sugestão pendente, com explicação.
- **Aquisitivo** usa o início e o fim declarados no documento de início do gozo, quando disponíveis. Com início informado e fim omitido, o último dia do intervalo de um ano é uma sugestão identificada como tal. Para início em 29/02 com aniversário inexistente, o fim permanece indeterminado. A referência e a admissão não fabricam início aquisitivo. [Leiaute oficial S-1.2](https://www.gov.br/esocial/pt-br/documentacao-tecnica/leiautes-esocial-v-1-2-versao-s-1-2-nt-05-2024/index.html) · [Leiaute oficial S-1.3](https://www.gov.br/esocial/pt-br/documentacao-tecnica/leiautes-esocial-versao-s-1-3-nt-08-2026/index.html/view#2230_infoAfastamento_iniAfastamento_perAquis)
- **Cálculo** preserva as duas datas informadas e permite até 60 competências, inclusive. A data de referência pode estar fora dessa janela. Os limites e o término de férias são inclusivos.

A interseção diária registra os dias na janela, dentro e fora da vigência cadastrada e com vigência indeterminada. Dentro da vigência conhecida, são contados separadamente férias documentadas, outros afastamentos documentados e cobertura indeterminada de afastamento. Um término aberto ou conflitante permanece incerto. Os totais representam dias de calendário. A apuração de jornada exige evidência própria. Admissão ausente ou situação de desligamento sem data deixam a vigência indeterminada onde faltam limites conhecidos.

### Política preliminar

A política `revisao_documental_v1` deixa fora da vigência somente competências cuja interseção com a janela está toda antes da admissão ou após o desligamento conhecidos. Dentro da vigência, remuneração publicada, inclusive zero explícito, torna a competência candidata à revisão de cálculo, independentemente da presença de férias. Datas incertas, afastamentos sem confirmação, falta de remuneração publicada do vínculo, falta de informação da competência e conflito documental ficam em revisão, com motivo em português. O estado de remuneração permanece disponível mesmo quando outra evidência determina a revisão. A presença de folha mensal do empregador permite distinguir um vínculo sem remuneração publicada de uma competência sem informação e não prova o fechamento completo da folha.

A decisão é preliminar. A aprovação do DP continua necessária para um perfil financeiro definitivo. A E2 não modifica rubricas, remunerações, decisões de reconciliação, divisor ou cálculo de médias.

### Exemplo reproduzível

`GET /api/esocial/medias/periodos?empresa=1&vinculo=1&referencia=2025-05-05&inicio_calculo=2025-04-20&fim_calculo=2025-06-30&politica=revisao_documental_v1`

Os identificadores do exemplo são fictícios. A validação gera os ZIPs no teste, publica o término antes do início e confere a reconciliação entre duas importações. A resposta preserva início aquisitivo em 20/04/2024, fim sugerido em 19/04/2025, gozo de 05/05/2025 a 03/06/2025 e início da janela de cálculo em 20/04/2025. São 27 dias de férias em maio e três em junho.

## Inventário e banco

| Arquivo | Alteração |
|---|---|
| `crates/module-esocial/src/lib.rs` | Registra o motor E2 com o recurso nativo de processamento já existente. |
| `crates/module-esocial/src/payroll_averages.rs` | Tipos de entrada, saída e reunião de evidências por competência. |
| `crates/module-esocial/src/payroll_averages/periods.rs` | Janela validada, iteração mensal e sugestão aquisitiva ligada ao gozo documentado. |
| `crates/module-esocial/src/payroll_averages/eligibility.rs` | Interseção diária e política versionada de elegibilidade preliminar. |
| `crates/module-esocial/src/payroll_averages/tests.rs` | Vetores sintéticos de calendário, evidência e política. |
| `src/payroll_averages_http.rs`, `src/payroll_averages_http/repository.rs` | Endpoint de leitura e snapshot com controle por empresa e vínculo. |
| `src/absence_http.rs`, `src/absence_http/repository.rs`, `src/absence_http/evidence.sql` | Reúne em lote os mesmos fatos mensais consumidos pela E1 e pela E2. Os campos da resposta E1 são preservados. |
| `src/auth/policy.rs`, `src/lib.rs`, `src/main.rs` | Registro e política de acesso da rota. |
| `tests/payroll_periods.rs` | Integração PostgreSQL com o worker, dois ZIPs gerados, papéis e cenários de limite. |
| `docs/fix-002/etapa-1.md` | Registro sanitizado do aceite informado pelo proprietário. |
| `docs/fix-002/etapa-2.md` | Decisões, validação, limitações e rollback da E2. |

A E2 usa as migrações 0001–0019 existentes. Não há novos objetos persistentes, privilégios, configuração ou dependências. O estado é calculado durante a consulta a partir dos dados publicados.

## Limitações e rollback

A E2 considera competência mensal com remuneração publicada do vínculo, sem expandir rubricas, valores retroativos ou verbas anuais para elegibilidade. O valor zero é explícito quando os itens mensais publicados do vínculo têm valor zero. A elegibilidade preliminar não certifica dias trabalhados, confirmação pelo DP ou folha fechada. A leitura atual usa uma referência e um vínculo por requisição. As próximas etapas permanecem dependentes de aceite.

Em uma implantação futura, preparar binário e assets juntos com `cargo leptos build --release --cargo-frozen`. A base já deve estar em 0019 pelo procedimento da E1. Para reverter a E2, restaurar o par web/assets de `824cf96` e preservar o worker E1 e a migração 0019. Não há dados E2 a converter ou descartar. A validação desta entrega usa exclusivamente o ambiente de desenvolvimento.

## Matriz de validação

| Critério | Esperado | Observado | Estado |
|---|---|---|---|
| Formatação e par de desenvolvimento | Fonte formatada e builds nativo e WASM compatíveis. | `cargo fmt --all -- --check`, `git diff --check` e `cargo leptos build --cargo-frozen`. | Passou |
| Três períodos independentes | Férias atravessam maio e junho com datas aquisitivas e janela separadas. | O teste unitário e o PostgreSQL confirmaram 27 e três dias. O aquisitivo iniciou em 20/04/2024 e a janela em 20/04/2025. O fim de gozo e seu documento vieram de um ZIP distinto, recebido primeiro. | Passou |
| Bordas de calendário e emprego | Dias inclusivos, janela parcial, admissão, desligamento e máximo de 60 meses. | Unitários conferiram interseção parcial, 29/02, fim aquisitivo declarado e mês integralmente fora da vigência. A API aceitou 60 competências e retornou 400 para 61. | Passou |
| Evidência insuficiente | Afastamento aberto, datas ausentes e conflito permanecem em revisão. | Abertura e sobreposição não produziram dias confirmados nas datas incertas. A ausência de admissão ou do fim de um vínculo marcado como desligado deixou a vigência indeterminada. O término sem início não produziu sugestão antes da reconciliação. | Passou |
| Cobertura e política | Preservar os cinco estados de remuneração e não excluir meses por férias. | A consulta aos ZIPs produziu, em meses distintos, falta de informação, remuneração publicada, zero explícito, vínculo sem remuneração publicada e retificação pendente. Maio e junho ficaram candidatos na política preliminar. Política desconhecida retornou 400. | Passou |
| Isolamento por vínculo e por empresa | Um CPF compartilhado não transfere fatos entre vínculos. Leitor vê somente o escopo atribuído. | A rota exibiu dois vínculos sintéticos da mesma empresa sem trasladar férias entre eles. Vínculo de outra empresa e empresa sem atribuição retornaram 403. Acesso sem sessão retornou 401. | Passou |
| Navegador autenticado e reinício | Autorizar o administrador e a leitora, rejeitar escopo forjado e manter resultado após reinício. | O Chromium confirmou o cenário 27/3, as recusas, o cabeçalho `no-store` e a resposta idêntica com a mesma sessão após reiniciar o servidor descartável. | Passou |
| Navegador da Consulta | Preservar filtros, contexto, leitura e exportação da Consulta anterior. | O roteiro integrado de Chromium conferiu as taxas, a troca de empresa, a recusa de escopo externo e a guarda de autorização da exportação antes da entrega. Nenhuma tela foi alterada pela E2. | Passou |
| Comparação E1/E2 | Respostas e planilhas existentes equivalentes com a mesma base. | Cinco JSONs de evidência E1 e quatro JSONs da Consulta foram idênticos entre os binários. Os quatro XLSX dos modos padrão, zero, taxa decimal precisa e transcorrido coincidiram após normalizar metadados. | Passou |
| Suíte financeira e verificação independente | Preservar o motor, a exportação e a conferência da fonte retida. | `scripts/verify.sh` executou 49 testes do módulo eSocial, 39 unitários da plataforma e sete HTTP eSocial. LibreOffice conferiu 287 fórmulas em cada exportação e 266 na referência, sem divergência nas saídas válidas. A auditoria de origem comparou um evento e seis itens efetivos e detectou a alteração fictícia de um centavo. | Passou |
| Regressões PostgreSQL | Preservar cadastro, Consulta, espaço de trabalho, ingestão, conta inicial, sessão e controles de publicação. | Passaram `registry_http`, `consultation_http`, `workspace_http`, `ingest_jobs`, `admin_bootstrap`, os dois testes `auth_transactions`, expiração no lock de catálogo e limite concorrente por conta. A regressão `absence_e1` passou com recuperação idempotente, retificação, exclusão, isolamento e comparação financeira. As migrações 0001–0019 coincidem com a base da E2. | Passou |
| Implantação, release e dados reais da E2 | Exercícios em autorização posterior. | A execução usou builds de desenvolvimento e fontes sintéticas. O aceite com dados reais registrado nesta entrega pertence à E1. | Não executado |

O ensaio PostgreSQL de E2 usa `cargo test --locked --features ssr --test payroll_periods -- --ignored --test-threads=1`. Ele exige o banco descartável `payroll_e2_test`, com 0001–0019 aplicadas, os três perfis em `E2_TEST_OWNER`, `E2_TEST_WEB` e `E2_TEST_WORKER`, e armazenamento identificado por `ESOCIAL_STORAGE_DIR` em um subdiretório privado de `/tmp/fix002-e2/`. Os XMLs e ZIPs são gerados pelo teste.

A primeira compilação apontou a restrição de vida útil exigida pelo SQLx para decodificar o DTO compartilhado. O tipo foi ajustado. Uma compilação histórica no mesmo destino também deixou dependências com o conteúdo da revisão anterior. Depois de isolar o binário histórico e recompilar os crates atuais, toda a sequência aplicável passou.

## Gestão de recursos e encerramento

| Item | Registro |
|---|---|
| Worktree e recuperação | A E2 reutilizou o worktree oficial. `main` permaneceu em `2b9e3d1` com 14 entradas locais preservadas. FIX-001 permaneceu limpo em `001481b`. |
| Recursos antes e depois | Aproximadamente 98 GiB disponíveis em disco, 4% de inodes usados e 10 GiB de memória disponível nos dois momentos. Cargo usou dois trabalhos e compilação incremental desativada. |
| Artefatos preservados | Cerca de 6,7 GiB em `target/`, com 3,9 GiB em `debug/`, 1,4 GiB em `front/`, 1,4 GiB no release preexistente, 114 MiB no destino WASM e 32 MiB em `site/`. O binário web de desenvolvimento ao final é idêntico ao usado nos ensaios Chromium. |
| Ambiente descartável | PostgreSQL 17 UTF-8, 12 bancos em um cluster por socket privado, perfis Chromium e armazenamento sintético. A árvore histórica extraída para testar a E1 ficou no diretório temporário e nunca foi registrada como worktree. |
| Processos e limpeza | Encerrados os servidores web, Chromium, workers e o cluster do ensaio. As portas 18702, 18703, 18705 e 56602 ficaram sem listeners. Removidos somente os caminhos identificados `/tmp/fix002-e2`, `/tmp/fix002-e1` e `/tmp/fix002-integration`, aproximadamente 664 MiB. |
| Limitações e manutenção | Sem falhas de disco ou memória. O build WASM manteve o aviso preexistente do helper de períodos da Consulta. Compilar revisões históricas em destinos separados e recompor o par com Cargo Leptos quando testes alterarem o binário de desenvolvimento. |

O banco ativo e os serviços instalados ficaram fora da execução. A entrega, em commits locais, aguarda aceite humano.

## Aceite após implantação

O proprietário aprovou a entrega `13f0659` após validar o endpoint autenticado com evidências reais. Foram confirmados os três períodos distintos, uma janela de 365 dias com interseção em 13 competências e férias com 27 dias em maio e três em junho. As 13 competências tinham remuneração mensal publicada. A elegibilidade preliminar preservou a revisão de meses com férias, e a Consulta de horas extras manteve seu comportamento. Este registro contém apenas conclusões e contagens.
