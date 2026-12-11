# FIX-002 E3 — Médias da folha, seleção individual e divisores

Base aprovada `13f0659`, revisão de código `c1f8d2ed98d041816c31aacfdeaaa5776accb1d1`, branch `fix-002-base`, worktree `/home/dev/projects/platform-bootstrap-fix-002`. O [aceite de E2](etapa-2.md#aceite-após-implantação) precede a autorização de E3.

## Plano e desenho da interface

A E2 entrega evidência por vínculo pela API. A E3 a apresenta no eSocial e calcula, por vínculo, uma média de conferência com seleção explícita. A tela nova é **eSocial → Médias da folha**. A moldura, a autorização, o contexto empresarial, as proteções de troca de empresa e os componentes de tabela seguem o produto atual.

```text
eSocial › Médias da folha                       Empresa de trabalho
Finalidade           Referência       Início do cálculo     Fim do cálculo
Busca por nome ou matrícula           Vínculos selecionados             Consultar
──────────────────────────────────────────────────────────────────────────────────
Vínculo               Meses incluídos    Divisor    Valor médio    Horas médias
[Conferir competências e períodos]
  Aquisitivo · Gozo · Cálculo
  Competência  Cobertura  Dias de férias  Base em R$  Horas  Decisão
  Método de divisor                  Numerador e resultado após revisão
  Justificativa                       Recalcular         Salvar revisão
```

Em tela estreita, os filtros ficam empilhados. As tabelas mantêm rótulos e rolagem interna. A pesquisa é paginada, e a seleção se conserva ao navegar entre páginas. A tela prevê carregamento, ausência de vínculos ou resultados, erro recuperável, evidência incompleta, cálculo indisponível e perfil somente leitura. Um conflito de gravação mantém o rascunho em edição.

## Plano técnico

- Ler os vínculos selecionados e as competências em um snapshot empresarial, reutilizando E1, E2, a projeção de remuneração publicada e as regras de rubricas vigentes da Consulta. Limitar a 60 competências e 60 vínculos por consulta. A busca pode percorrer empresas com mais vínculos por páginas.
- Fazer o cálculo em Rust com decimal, por vínculo e competência. A seleção inicial é vazia. Candidata, incluída, excluída e em revisão são estados distintos, e a janela continua visível por inteiro.
- Usar as inclusões de valor e de horas do perfil de rubricas aplicável. Somar os valores mensais publicados selecionados, inteiros dentro da competência. Exibir pendências e falta de quantidade sem misturar horas e moeda.
- Contar no divisor elegível apenas as competências incluídas e candidatas. Por ocorrência, contar um mês incluído quando houver ao menos um movimento de rubrica selecionada com valor ou quantidade diferente de zero, inclusive estorno. O divisor fixo é explícito por vínculo. Com divisor zero o resultado fica indisponível. A finalidade informa a conferência e identifica a revisão, sem alterar as regras do motor nesta etapa.
- Salvar somente quando o operador solicita, com justificativa. A migração aditiva 0020 guarda versões imutáveis por empresa, vínculo, finalidade, referência e janela. Cada versão guarda autor, data, versão da política e estados anterior e posterior. A operação confirma permissões de folha e resolução de pendências, revalida a sessão e rejeita versões obsoletas.
- A validação cobre 13 competências com seleção explícita de 12, exclusão, fixo, ocorrência, zero, ausência, rubricas pendentes, vários vínculos, escopo, concorrência, revogação, recarga e reinício. Reexecutar E1, E2, a Consulta e o verificador XLSX, e inspecionar o fluxo real em Chromium nas três resoluções.

## Decisões que dependem do DP

A regra de ocorrência e a elegibilidade são de conferência. A classificação específica por finalidade, o tratamento definitivo de competências sem movimento, retroativos e avos, e o aproveitamento como lançamento de folha ainda precisam de decisão do DP. As finalidades **Consulta personalizada** e **Conferência de férias** identificam o propósito da revisão. As regras de rubricas por finalidade, conversão salarial, férias legais, terço e exportação própria pertencem às etapas posteriores.

## Interface e fluxo entregue

Em **eSocial → Médias da folha**, escolha a empresa de trabalho, a finalidade, a referência, o início e o fim do cálculo. Busque por nome ou matrícula, adicione os vínculos e selecione **Consultar vínculos**. A tabela resume cada vínculo. **Conferir** abre apenas o detalhe daquela linha, com período aquisitivo, gozo, janela, afastamentos documentados e evidência de cada mês.

Em **Decisão**, escolha **Incluir**, **Excluir** ou **Sem decisão**. A ação **Incluir candidatas sem decisão** mantém escolhas individuais anteriores. Escolha o método de divisor, digite o valor quando o método for fixo e use **Recalcular**. Para guardar a revisão, informe a justificativa e selecione **Salvar revisão**. Uma conta com permissão de leitura pode simular e consultar estados salvos. Para reabrir uma revisão após recarga, consulte o mesmo vínculo, finalidade, referência e janela.

Um conflito de gravação retorna 409 e conserva a seleção, o divisor e a justificativa no rascunho. **Recarregar revisão salva** pede confirmação antes de substituir alterações locais. A revisão guardada registra as decisões. O cálculo continua lendo as evidências e regras vigentes quando é executado novamente.

## Arquitetura e política aplicada

O cálculo recebe competências produzidas pela E2 e parcelas do vínculo resolvidas na projeção de remuneração efetiva de produção. O snapshot compartilha a leitura documental em lote e carrega o catálogo e o perfil vigentes, com as exceções da empresa e a precedência de rubricas exatas ou genéricas da Consulta. Classificações em conflito ou pendentes são exibidas. A seleção da janela recorta os fatos diários. A base usa a parcela mensal, sem rateio diário.

| Método | Divisor | Numerador |
|---|---|---|
| Competências incluídas e candidatas | Conta somente a interseção desses dois conjuntos. | Soma somente parcelas classificadas de competências incluídas. |
| Competências com ocorrência | Conta cada competência incluída com ao menos um valor ou quantidade selecionada diferente de zero. O estorno conta e o estorno compensado no mesmo mês mantém o movimento documentado. | Aplica a mesma seleção de parcelas mensais. |
| Fixo | Usa o decimal informado para aquele vínculo. | Excluir competências altera a soma e preserva o fixo. |

A política `conferencia_documental_v1` diferencia o zero explícito, o zero de ocorrência e a falta de informação. O valor de uma rubrica em revisão fica fora da parte conhecida da base. Uma inclusão com evidência insuficiente impede uma média conclusiva. Quantidade ausente mantém a média de horas indisponível, e também torna incompleto o divisor por ocorrências quando o mês carece de outro movimento comprovado. Os resultados são decimais. O arredondamento e a formatação em português acontecem somente na exibição, pelo formatador da Consulta.

A API lote usa `payroll.read` na empresa e valida cada vínculo. A gravação usa também `relationships.resolve` no mesmo escopo, com CSRF, guarda da sessão e revalidação transacional das duas permissões. A revisão é vinculada a empresa, vínculo, finalidade, referência, janela e política. O índice único e a chave de versão rejeitam gravações concorrentes, inclusive quando duas sessões começam sem uma revisão. A auditoria de plataforma e a versão imutável são gravadas na mesma transação.

## Migração e rollback

A migração `0020_payroll_average_revisions.sql` acrescenta um índice de identidade empresarial do vínculo e a tabela `esocial.payroll_average_revisions`. A tabela referencia empresa, vínculo e autor, guarda versão anterior e posterior e concede apenas leitura e inserção à aplicação. O worker continua operando nos objetos de publicação já existentes. As migrações 0001–0019 e as origens publicadas são preservadas.

Em ambiente autorizado, o proprietário do banco aplica 0020 com o executável E3 e o comando `platform-web --migrate`. O binário web e seus assets devem vir da mesma revisão. Para rollback, restaurar em conjunto o binário web e os assets da E2 e conservar a migração e as revisões salvas. Dados publicados, worker e Consulta de horas extras seguem seu fluxo anterior. O retorno à E3 pode reabrir as revisões já gravadas.

## Inventário de arquivos

| Arquivo | Alteração |
|---|---|
| `crates/module-esocial/src/payroll_review.rs`, `crates/module-esocial/src/payroll_review/calculate.rs` | Contratos de revisão e motor decimal E3 com unitários de ocorrência, evidência e seleção. |
| `crates/module-esocial/src/lib.rs`, `crates/module-esocial/src/payroll_averages.rs` | Registros do módulo E3 e disponibilização dos tipos de cobertura da E2. |
| `crates/module-esocial/src/consultation.rs`, `crates/module-esocial/src/consultation/calculate.rs` | Disponibilizam a resolução já existente de rubricas para a leitura E3. |
| `src/consultation_http.rs`, `src/consultation_http/repository.rs` | Disponibilizam a leitura de regras vigentes e catálogos. |
| `src/absence_http/evidence.sql`, `src/absence_http/repository.rs` | Parametrizam a evidência existente para leitura por lote, mantendo o retorno dos consumidores E1/E2. |
| `src/payroll_workspace.rs`, `src/payroll_workspace/repository.rs`, `src/payroll_workspace/revisions.rs` | Pesquisa, conferência, carregamento de fatos e gravação versionada. |
| `src/app.rs`, `src/app_shell.rs`, `src/auth/policy.rs`, `src/lib.rs`, `src/main.rs` | Entrada no eSocial, regras de rota e registro dos módulos. |
| `src/payroll_workspace_page.rs`, `src/payroll_workspace_page/state.rs`, `src/payroll_workspace_page/report.rs`, `style/main.css` | Interface, paginação, rascunho, exibição do resultado e adaptação às larguras usadas no aceite. |
| `migrations/0020_payroll_average_revisions.sql` | Persistência e privilégios limitados da revisão. |
| `tests/payroll_review.rs`, `tests/support/payroll_e3.sql` | Teste de integração e dados fictícios. |
| `docs/fix-002/etapa-2.md`, `docs/fix-002/etapa-3.md` | Aceite sanitizado de E2 e entrega de E3. |
| `docs/fix-002/capturas-e3/selecao-1920x1080.png`, `selecao-1366x768.png`, `selecao-390x844.png` | Seleção e filtros nas três larguras. |
| `docs/fix-002/capturas-e3/conferencia-1920x1080.png`, `conferencia-1366x768.png`, `conferencia-390x844.png` | Períodos e competências nas três larguras. |
| `docs/fix-002/capturas-e3/decisao-390x844.png`, `resultado-1366x768.png`, `lote-1366x768.png` | Controle móvel, média recalculada e conferência de lote. |

## Validação

| Exercício | Esperado | Observado | Estado |
|---|---|---|---|
| Janela anual, férias e decisão explícita | 365 dias em 13 competências. Retirar um mês de uma seleção de 13 recalcula o resultado com 12 incluídas. | O PostgreSQL retornou 13 candidatas e divisor inicial zero. O caso de férias mostrou 27 dias em maio e três em junho. Com 13 decisões, o numerador foi R$ 1.200. Ao excluir abril de 2026, passou a R$ 1.100 e o divisor passou de 13 a 12. | Passou |
| Divisores e evidências | Valor zero permanece explícito, estorno conta como ocorrência, fixo independe da seleção e divisor zero deixa média indisponível. | A mesma seleção com zero explícito contou 11 ocorrências. O fixo 10 resultou em R$ 110 de média. Unitários testaram estorno compensado, isolamento por rubrica e ocorrência confirmada com quantidade ausente. A API preservou o estado de falta de informação e as rubricas pendentes. | Passou |
| Alcance e identidade | Calcular zero, um e dezenas de vínculos, com limites explícitos e sem compartilhar dados por CPF. | A busca paginou 38 vínculos, e a consulta aceitou o lote inteiro. Dois vínculos da mesma pessoa tiveram divisores 12 e 2. O limite de 60 retornou todos os vínculos e 61 foi recusado com 400. | Passou |
| Estado, autoria e autorização | A edição guarda antes/depois e justificativa. Versões concorrentes e revogação durante a espera impedem gravação indevida. | Duas requisições à mesma revisão retornaram 200 e 409. A segunda versão encadeou os estados, houve duas entradas de auditoria e uma revogação durante a guarda retornou 403 sem criar revisão. O leitor recebeu resposta de leitura, sem capacidade de escrita. A aplicação não tem UPDATE na tabela E3, e o worker não tem INSERT. | Passou |
| Contratos anteriores | JSON e XLSX existentes equivalentes entre E2 e E3 com as mesmas fontes publicadas. | Comparação direta dos binários no mesmo banco fictício confirmou cinco respostas E1, uma matriz E2 e quatro respostas da Consulta idênticas. Os quatro pares dos XLSX padrão, zero, percentual preciso e transcorrido coincidiram após normalizar metadados. | Passou |
| Compilação e formato | Fonte formatada e build nativo/WASM compatível. | Passaram `cargo fmt --all -- --check`, `git diff --check`, `cargo leptos build --cargo-frozen` e o check WASM da suíte. | Passou |
| Regressões financeiras e PostgreSQL | Preservar E1, E2, Consulta, cadastro, ingestão e autorização. | Passaram as suítes dedicadas E1 e E2, Consulta, cadastro, espaço de trabalho, ingestão, bootstrap, os dois ensaios de autorização transacional, limite de conta e expiração em lock do catálogo. A auditoria de origem conferiu seis itens efetivos e detectou o desvio sintético. | Passou |
| Verificação padrão e recálculo | Preservar testes existentes e recalcular por um segundo motor. | `scripts/verify.sh` confirmou 52 testes eSocial, 39 unitários da plataforma e sete HTTP eSocial. LibreOffice recalculou 287 fórmulas em cada exportação e 266 na referência, sem divergência nas saídas corretas. | Passou |
| Chromium 1920×1080, 1366×768 e 390×844 | Operar busca, seleção, revisão, recálculo e proteção de concorrência nas larguras adotadas. | Administrador, Operador e Leitor usaram a aplicação autenticada. O Chromium confirmou média de R$ 91,67, ocorrência, fixo 10,5 com média de R$ 104,76, divisor zero, lote de 31 vínculos, decisão alcançável a 390 px e bloqueio de gravação para a leitora. Recarga e reinício reabriram a decisão salva. O conflito manteve a justificativa do segundo rascunho. | Passou |
| Consulta no Chromium | Preservar filtros, contexto empresarial e revalidação da exportação. | O roteiro integrado conferiu taxas, contexto, recusa de empresa externa, descarte de resposta obsoleta e revalidação de autorização do XLSX. | Passou |
| Implantação e entradas privadas | Execução posterior sob autorização. | Foram usados apenas desenvolvimento e dados fictícios. Build de release, implantação E3 e validação privada não foram executados. | Não executado |

O primeiro ensaio no navegador detectou que a representação decimal da tela truncava o valor exibido. O reuso do formatador da Consulta corrigiu a exibição sem arredondar o cálculo interno. A compilação nativa de testes também exigiu reduzir a profundidade dos tipos dos componentes Leptos. A organização dos componentes foi ajustada sem mudar a configuração global de compilação.


### Capturas inspecionadas

- Seleção em [1920×1080](capturas-e3/selecao-1920x1080.png), [1366×768](capturas-e3/selecao-1366x768.png) e [390×844](capturas-e3/selecao-390x844.png).
- Conferência em [1920×1080](capturas-e3/conferencia-1920x1080.png), [1366×768](capturas-e3/conferencia-1366x768.png) e [390×844](capturas-e3/conferencia-390x844.png).
- [Decisão na tabela rolável a 390 px](capturas-e3/decisao-390x844.png), [resultado recalculado](capturas-e3/resultado-1366x768.png) e [lote](capturas-e3/lote-1366x768.png).

A página manteve a largura do viewport nas três resoluções. A tabela mensal usa rolagem horizontal no celular. Os controles nativos de data seguem a localização do navegador. O detalhe exibe as datas em dia, mês e ano. Rótulos longos de opções aparecem completos ao abrir o seletor de método.

Para repetir a integração E3, preparar o PostgreSQL descartável `payroll_e3_test` em 0020. Configurar `E3_TEST_OWNER` e `E3_TEST_WEB` para a instância descartável e executar `cargo test --locked --features ssr --test payroll_review -- --ignored --test-threads=1`. O teste carrega `tests/support/payroll_e3.sql` em uma base vazia. O roteiro padrão complementar é `scripts/verify.sh`.

## Recursos e encerramento

| Item | Registro |
|---|---|
| Worktree | A E3 reutilizou `/home/dev/projects/platform-bootstrap-fix-002`. `main` permaneceu em `2b9e3d1` com as 14 entradas locais preservadas. FIX-001 permaneceu limpo em `001481b`. |
| Recursos antes e depois | Cerca de 98 GiB disponíveis antes e 97 GiB depois, 4% de inodes usados e aproximadamente 10 GiB de memória disponível nas medições de início e encerramento. Cargo usou dois trabalhos por configuração, com incremento e símbolos de depuração desativados para os builds de validação. |
| Artefatos mantidos | 6,9 GiB em `target/`, incluindo 4,1 GiB em `debug/`, 1,4 GiB em `front/`, 1,4 GiB de release preexistente, 114 MiB no alvo WASM e 35 MiB em `site/`. O binário de desenvolvimento mantido coincide byte a byte com o utilizado no Chromium. |
| Ambientes descartáveis | Um cluster PostgreSQL 17 UTF-8 com 13 bancos de teste, socket privado, perfis Chromium e armazenamento sintético. O executável de referência pré-E1 foi compilado em destino separado dentro da árvore temporária, sem criar outro worktree. |
| Ciclo de vida e limpeza | Encerrados os servidores HTTPS, os perfis Chromium, o worker de teste e o cluster descartável. As portas 18712, 18713, 18715 e 56612 ficaram sem listeners. Removidos exclusivamente os diretórios de teste identificados, cerca de 2,3 GiB. |
| Limitações e manutenção | Sem falhas de disco ou memória. O build WASM apresentou o aviso preexistente do helper de períodos da Consulta. Para validação de navegador, preservar o par gerado pelo Cargo Leptos depois de comandos Cargo que substituam o binário dev. |

A E3 foi validada em desenvolvimento e permanece em commits locais à espera do aceite humano. A execução deixou o banco ativo e os serviços instalados fora do ambiente de validação.
