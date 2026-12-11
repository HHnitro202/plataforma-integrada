# Console de administração

No menu lateral, selecione **Administração**. O link e a página inicial exigem a permissão de administrar usuários. Auditoria e Segurança exigem leitura de auditoria. As telas são renderizadas no servidor. O navegador recebe somente os dados necessários à tela, com `Cache-Control: no-store`.

| Caminho | Tela | Permissão |
| --- | --- | --- |
| `POST /api/admin-console-access` | Visibilidade da Administração no menu lateral | Sessão autenticada com origem válida; retorna a presença de `users.manage` |
| `GET /administracao`, `/administracao/` | Visão geral e redirecionamento canônico | `users.manage`; as seções de auditoria exigem `audit.read` |
| `GET /administracao/usuarios` | Diretório, busca e ações de conta | `users.manage` |
| `POST /administracao/usuarios` | Criação, recuperação, status, funções e revogação em massa de sessões | `users.manage`, sessão recente e escopo quando houver empresa |
| `GET /administracao/funcoes` | Matriz de funções e origem das permissões efetivas | `users.manage` |
| `GET /administracao/empresas` | Atribuições por usuário ou por empresa | `users.manage` e escopo das empresas exibidas |
| `POST /administracao/empresas` | Conceder ou remover vínculos por empresa em lote | `users.manage`, sessão recente e `companies.access` na empresa |
| `GET /administracao/sessoes` | Sessões vigentes | `users.manage` |
| `POST /administracao/sessoes` | Revogação individual | `users.manage` e sessão recente |
| `GET /administracao/processamentos` | Fila e importações visíveis | `users.manage`; eSocial também exige acesso a `imports.history` |
| `GET /administracao/auditoria` | Eventos e seus detalhes | `audit.read`; eventos de negócio exigem acesso a todas as empresas do evento |
| `GET /administracao/seguranca` | Indicadores de autenticação e contas | `audit.read` |
| `GET /administracao/saude`, `/administracao/configuracoes`, `/administracao/diagnostico`, `/administracao/ajuda` | Estado operacional, configuração, diagnóstico e ajuda | `users.manage` |

Toda escrita usa a proteção CSRF existente. Nas atribuições em lote, o servidor resolve os nomes, adquire os guardas dos usuários na ordem estabelecida, revalida a sessão e o acesso à empresa, e registra cada alteração real na mesma transação. Uma repetição idêntica não duplica o vínculo nem a auditoria. Um lote aceita até 20 usuários em uma empresa. A remoção de uma atribuição explícita não remove o acesso concedido por outra função.

## Guia de operação

1. Em **Usuários**, crie uma **Conta padrão** ou um **Administrador**. A conta padrão pode ser criada com o cadastro de empresas vazio. Entregue o código de ativação por um canal seguro.
2. Use **Acesso às empresas** para localizar a conta ou a empresa. Escolha Leitor ou Operador e revise o resultado após salvar.
3. Abra **Permissões efetivas** na ficha da conta para ver cada permissão e a função que a concede. As funções existentes são consultáveis na matriz e definidas no banco. O modelo vigente permite que permissões explícitas em uma função global cubram todas as empresas. A migração 0018 restaura todas as permissões da aplicação para o Administrador global, incluindo Manutenção. Essa atribuição cobre empresas atuais e futuras, inclusive quando o cadastro ainda está vazio. Para contas padrão, conceda Operador ou Leitor por empresa em **Acesso às empresas**.
4. Recupere uma conta por meio da ação **Gerar código de recuperação**. Use **Sessões** para revogar uma sessão específica e a ficha de usuário para revogar todas.
5. Consulte **Processamentos** para identificar a fase e o erro. A aprovação de manutenção continua sendo uma operação do servidor. Use o histórico do eSocial para as ações permitidas à sua conta.
6. Em **Auditoria**, filtre por data, autor, código da ação, resultado, recurso ou empresa. Abra um evento para copiar sua referência. Eventos com escopo desconhecido ficam fora da consulta.
7. Em **Saúde do sistema**, compare banco, processador e armazenamento. Espaço livre é medido no volume do armazenamento gerenciado. O cache das sondagens dura até 30 segundos. Para suporte, copie o resumo em **Diagnóstico**.

## Implementação e limitações

- `admin_panel.rs` concentra as telas de visão geral, sessões, segurança e auditoria. `admin_access.rs` inspeciona papéis e relações por empresa. `admin_jobs.rs` consulta a fila existente e reaplica a visibilidade do histórico. `admin_system.rs` expõe sondagens e configurações de implantação, com ajuda em `admin_help.html`.
- A administração de contas e seus guardas permanecem em `administration.rs`. A camada de autenticação protege tanto a rota quanto o acesso aos recursos dentro das consultas e das transações.
- A implantação atual não oferece edição de configurações por navegador, funções personalizadas, monitoramento de backups ou atribuição confiável para todos os trabalhos anteriores. A conta de serviço normalmente não lê o histórico de migrações; a saúde informa quando esse estado é desconhecido. Diagnósticos não incluem caminhos, credenciais, tokens ou documentos.
- As barras de processamento agrupam os trabalhos por data de envio e usam o estado atual de cada trabalho. A lista mostra quantos XML foram registrados quando essa informação está disponível; a fila existente não disponibiliza um percentual confiável para todos os trabalhos.

## Implantação e rollback

Compile o frontend e o servidor pelo fluxo usual (`cargo leptos build`). A aplicação suporta os modos HTTP direto, HTTPS nativo e proxy confiável já configurados. Mantenha a mesma configuração e as credenciais dedicadas ao processador. O administrador inicial continua sendo provisionado em console protegido com `platform-web --provision-admin NOME_DE_USUARIO`. Acompanhe o procedimento de recuperação na documentação de identidade.

A migração aditiva 0018 atualiza as permissões dos administradores existentes. Aplique-a com a conta proprietária e publique o binário e os assets da mesma compilação para que a navegação aceite a autorização global no cadastro vazio. Para reverter a interface, restaure o binário e o frontend anteriores. Em migrações futuras que adicionarem permissões à aplicação, inclua a concessão correspondente ao papel `administrator`. As concessões da 0018 continuam no banco após reverter o binário. Para reverter também a política, use uma migração compensatória revisada e aprovada. Alterações de cadastro, atribuições e revogações realizadas no console continuam no banco e na trilha de auditoria.

## Verificação em ambiente descartável

Execute `scripts/verify.sh` para a suíte sintética. Para Chromium, prepare um banco descartável com as migrações atuais e duas empresas fictícias. Inicialize a aplicação e provisione `alpha.admin` pelo console. Use as variáveis de teste descritas na [arquitetura de identidade](multi-user-identity.md), com `IDENTITY_TEST_DATABASE=identity_console_test` ou `identity_console_tls_test`. Em seguida, execute:

```bash
IDENTITY_TEST_UI=1 IDENTITY_TEST_ADMIN_CONSOLE=1 \
  IDENTITY_TEST_SCREENSHOTS=/tmp/plataforma-capturas \
  node scripts/test-auth-browser.mjs
```

O teste usa dois contextos independentes do Chromium e grava capturas com dados fictícios. Para verificar uma conta da versão anterior sem reenrolamento, use uma cópia descartável com a conta fictícia existente `alpha.admin` e `IDENTITY_TEST_EXISTING_ADMIN=1`. Use `IDENTITY_TEST_SIGNAL_PID` somente para indicar o PID do servidor descartável quando quiser verificar o desligamento com o Chromium conectado. Para testar armazenamento indisponível, configure uma origem gerenciada inválida no serviço de teste e use `IDENTITY_TEST_DEGRADED_STORAGE=1`. Esse modo encerra o teste após as verificações administrativas, pois as importações precisam do armazenamento.


Para verificar a recuperação depois de um desligamento, prepare o banco descartável vazio `identity_shutdown_worker_test`, aplique as migrações e os privilégios de `deploy/db-worker-grants.sql`, e informe o socket e a porta do PostgreSQL descartável:

```bash
IDENTITY_TEST_PG_SOCKET=/tmp/teste/multi-user-tools/socket IDENTITY_TEST_PG_PORT=55491 node scripts/test-shutdown.mjs
```

O teste segura o bloqueio de publicação, confirma o fim da sessão do processador após o prazo e reinicia o servidor na mesma porta. O evento fictício fica visível somente após a publicação recuperada.
