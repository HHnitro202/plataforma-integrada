# Plataforma Integrada - bootstrap 0.1.0

Initial source for the unified accounting platform. Application code is Rust: Leptos (SSR + WASM), Axum/Tokio, SQLx/PostgreSQL. PostgreSQL lives in a separate LXC and has its own pgAdmin web UI. No Python, PHP, or Node.js runtime is required by the platform itself (pgAdmin is a separate application and has its own dependencies).

## Scope and status

- Source for a Portuguese Leptos dashboard with actual PostgreSQL status and job counters, not hardcoded payroll data.
- Initial PostgreSQL migrations for shared companies and persistent jobs; reserved eSocial schema.
- Atomic `system.probe` job and unattended worker; real payroll job handlers, retries and leases are future work.
- Read-only nested ZIP/XML inventory command. It does not import personal data, validate eSocial signatures or acceptance, resolve receipts/retifications/exclusions, or calculate overtime.
- No authentication or production access controls yet. Web server refuses non-loopback binds. Do not reverse-proxy it, expose it to a LAN, or store payroll data in this development database.
- Overtime consultation exports an XLSX with editable rubric switches, worker worksheets, totals, and the applied reporting query.
- **Build status:** source prepared and static checks performed; no Rust toolchain, PostgreSQL server, or external dependency download was available in the authoring environment. Rust tests, WASM build, SQL execution and live services remain unverified. No Cargo.lock is included because dependencies could not be resolved. Generate and commit it on the first successful build.
- The confidential source ZIP and reference XLSX are deliberately not bundled. Keep them out of version control.

## 1. Prepare two Debian 13 LXCs

Example addresses only (replace throughout):

- PostgreSQL LXC: `10.0.0.20`, 2-4 vCPU, 4 GB RAM, 40-80 GB disk.
- Application LXC: `10.0.0.21`, 4 vCPU, 4-8 GB RAM, 40 GB disk.

Use unprivileged LXCs with static IPs or DHCP reservations; enable start at boot. Debian packages and native systemd services avoid Docker nesting requirements. Run the database setup as root. Build the application as an ordinary account with sudo access. Commands assume a fresh installation. Review firewall rules before applying them, and never expose TCP 5432 or the management UI directly to the internet.

## 2. Database LXC - PostgreSQL 17 and pgAdmin 4

SSH to the database LXC. Install PostgreSQL and the pgAdmin web package from the official repository:

```bash
apt update
apt install -y postgresql postgresql-client curl ca-certificates gnupg openssl
systemctl enable --now postgresql
pg_lsclusters
install -d -m 0755 /etc/apt/keyrings
curl -fsS https://www.pgadmin.org/static/packages_pgadmin_org.pub | \
  gpg --dearmor --yes -o /etc/apt/keyrings/packages-pgadmin-org.gpg
cat > /etc/apt/sources.list.d/pgadmin4.sources <<'APT'
Types: deb
URIs: https://ftp.postgresql.org/pub/pgadmin/pgadmin4/apt/trixie
Suites: pgadmin4
Components: main
Signed-By: /etc/apt/keyrings/packages-pgadmin-org.gpg
APT
apt update
apt install -y pgadmin4-web
/usr/pgadmin4/bin/setup-web.sh
```

The setup script prompts for the separate pgAdmin web account. This account is not a PostgreSQL role.

For bootstrap management over SSH, on the fresh dedicated database LXC change the Apache `Listen 80` directive in `/etc/apache2/ports.conf` to `Listen 127.0.0.1:80`, then run `apache2ctl configtest && systemctl restart apache2`. Check `ss -ltnp`. On your desktop, use:

```bash
ssh -L 5050:127.0.0.1:80 YOUR_SSH_USER@10.0.0.20
```

Open `http://127.0.0.1:5050/pgadmin4`. For later office-wide management, configure HTTPS and restrict access to administrators on a management network or VPN. Do not expose this bootstrap HTTP endpoint to the LAN.

### Create dedicated database and roles

Copy `deploy/db-roles.sql` to `/tmp/platform-db-roles.sql` on the database LXC, then:

```bash
chmod 644 /tmp/platform-db-roles.sql
runuser -u postgres -- psql -f /tmp/platform-db-roles.sql
```

This is a **one-time** fresh-database script. Set different strong passwords when prompted. `openssl rand -hex 24` generates URI-safe random passwords; keep them in your password manager. Do not put secrets in Git or shell history.

- `platform_owner`: owns the `platform` database, executes migrations. Never used by web or worker.
- `platform_app`: limited runtime account. Not a database owner or superuser.

### Permit only the application LXC

Check the existing configuration:

```bash
runuser -u postgres -- psql -c 'SHOW config_file;'
runuser -u postgres -- psql -c 'SHOW hba_file;'
runuser -u postgres -- psql -c 'SHOW ssl;'
```

For Debian 13's default PostgreSQL 17 cluster, edit `/etc/postgresql/17/main/postgresql.conf`, set the following (replace the IP and preserve the other settings):

```conf
listen_addresses = 'localhost,10.0.0.20'
password_encryption = 'scram-sha-256'
ssl = on
```

Debian normally provisions a local TLS certificate; if SSL is not already working, configure a valid certificate/key before continuing. In `/etc/postgresql/17/main/pg_hba.conf`, add these rules before any broader matching rule, retaining existing local administrative rules:

```conf
hostssl platform platform_app   10.0.0.21/32 scram-sha-256
# Only for initial migration and controlled maintenance windows:
hostssl platform platform_owner 10.0.0.21/32 scram-sha-256
```

Do not add `0.0.0.0/0` allow rules. Restart and verify:

```bash
systemctl restart postgresql
pg_lsclusters
ss -ltnp | grep 5432
runuser -u postgres -- psql -c "SELECT line_number,error FROM pg_hba_file_rules WHERE error IS NOT NULL;"
```

In the Proxmox or network firewall, allow TCP 5432 from the application LXC IP only, plus any explicitly approved administrative host if required. Use SSH for administration. The provided bootstrap connection uses `sslmode=require` to encrypt traffic, **without authenticating the server's identity**; before real payroll use, deploy a trusted internal CA/certificate with matching DNS name and use `sslmode=verify-full` with an appropriate `sslrootcert` file accessible to the service. Verify the connection is actually using TLS.

### Register PostgreSQL in pgAdmin

In pgAdmin, choose Register > Server. Name: `Accounting platform`; host: `127.0.0.1`; port: `5432`; maintenance database: `platform`; user: `platform_owner`; use its password. This account can administer the platform database, not every database on the cluster. Use local SSH/psql as `postgres` for cluster-wide administration; do not enable remote superuser login.

## 3. Application LXC - build Rust and WASM

Install build tools as root or via sudo:

```bash
sudo apt update
sudo apt install -y build-essential pkg-config libssl-dev curl ca-certificates git unzip postgresql-client binaryen
```

As an ordinary build user, install Rust and cargo-leptos:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
. "$HOME/.cargo/env"
rustup target add wasm32-unknown-unknown
cargo install cargo-leptos --locked
```

Upload and unzip this project to the build user's home directory (e.g. `~/platform-bootstrap`), then from its root:

```bash
cargo test -p module-esocial
cargo check -p platform-web --features ssr
cargo check -p platform-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown
cargo leptos build --release
```

If a dependency version or compiler issue occurs, retain the full build log. Use the generated `Cargo.lock` to make subsequent builds reproducible. Use the binary at `target/release/platform-web` (some cargo-leptos configurations use `target/server/release/platform-web`). The compiled web assets are in `target/site`.

### Run locally

For a fresh checkout, copy `.env.example` to `.env` and set `DATABASE_URL` with the host and password for `platform_app`. Keep an existing `.env` and edit it in place. A variable set in the process environment takes precedence over the value in `.env`. The development server uses the existing PostgreSQL setup for the dashboard. Start it from the project root.

```bash
cargo leptos watch
```

Open [the eSocial preview page](http://127.0.0.1:8080/esocial/previa), or choose **Prévia de processamento** in the eSocial workspace. Select **Meu computador**, pick a monthly ZIP or a single XML, enter the competence in `YYYY-MM` and the matrícula, and choose **Processar arquivo**. The additional percentage defaults to 4.5% and accepts a decimal comma or point. Use a processed eSocial export with its receipt. Preview results are shown in memory and never stored.

To enable **Pasta do servidor**, add `ESOCIAL_IMPORT_DIR=./fixtures/private` to your existing `.env` and restart the server. Relative paths are resolved from the server's working directory. The picker lists regular ZIP and XML files immediately inside that directory. Browser upload remains available without a directory setting.

The development listener binds to `0.0.0.0:8080`. `/health/live` can be reached by the VM's IPv4 address. Platform pages, APIs and readiness require a loopback connection, including through the SSH tunnel. The installed production service binds to `127.0.0.1:8080`.

`ESOCIAL_UPLOAD_MAX_BYTES` sets the browser file limit (default 32 MiB, maximum 128 MiB). The multipart body allows 16 KiB for form overhead and 256 bytes per text field, with a 30-second body read timeout. `ESOCIAL_MAX_CONCURRENT` sets the maximum concurrent import operations (default 2, range 1–8). The local picker scans at most 10,000 directory entries. The processing engine applies its ZIP expansion and nesting limits to both sources.

### Preview monthly eSocial remuneration from the CLI

```bash
cargo run --features ssr -- --preview-payroll fixtures/private/42225914.zip \
  --competence 2026-01 --matricula 59
```

The CLI also accepts a single XML. It runs before any database connection and emits the same result as the web interface. Pass `--additional-rate 0.045` to set the rate as a fraction. Compare the January results with `fixtures/private/referencia.xlsx`. The expected results are 21.00 hours, 1861.46 BRL, 83.76570 BRL additional, and 1945.23 BRL displayed total. Keep private documents under the Git-ignored `fixtures/private/`.

Run the synthetic tests and compilation checks from the project root.

```bash
cargo test -p module-esocial --locked
cargo test -p platform-web --features ssr --locked
cargo check -p platform-web --features ssr --locked
cargo check -p platform-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown --locked
```

### Check connectivity and migrate

```bash
psql 'host=10.0.0.20 dbname=platform user=platform_app sslmode=require' -W -c 'SELECT current_database(), current_user;'
```

From the same shell, run migrations with the owner account. The following assumes the passwords are hex-only to avoid URI escaping problems. Set `BIN` appropriately:

```bash
BIN=target/release/platform-web
[ -x "$BIN" ] || BIN=target/server/release/platform-web
read -rsp 'Migration database password: ' OWNER_PASSWORD; echo
DATABASE_URL="postgresql://platform_owner:${OWNER_PASSWORD}@10.0.0.20:5432/platform?sslmode=require" "$BIN" --migrate
unset OWNER_PASSWORD
```

After migration, remove the temporary remote `platform_owner` rule from `pg_hba.conf` on the database LXC, and reload PostgreSQL. Re-enable it only for controlled future migration windows. Never use the owner's password in the runtime environment.

### Install services

```bash
sudo install -d -m 0700 /etc/platform
sudo install -m 0600 deploy/runtime.env.example /etc/platform/runtime.env
sudoedit /etc/platform/runtime.env
# Replace DB host and REPLACE_PASSWORD with your actual platform_app credentials.
sudo bash deploy/install-app.sh
systemctl status platform-web platform-worker --no-pager
curl -fsS http://127.0.0.1:8080/health/live
curl -fsS http://127.0.0.1:8080/health/ready
```

The installer enables the web and import worker services at boot. Starting the web service also starts the worker. Both services run as `platform`, restart after failures, and use the private `/var/lib/platform/esocial` directory provisioned by systemd. The worker processes the existing PostgreSQL queue and stores original XML and ZIP uploads on the application host.

`/health/live` confirms the web process is serving requests. `/health/ready` returns JSON with separate `database`, `storage`, and `processor` states and uses HTTP 503 if any required component is unavailable. For details on startup failures, run `journalctl -u platform-web -u platform-worker -n 100`. The import screen gives users a short operational message. Optional source directories have no effect on readiness.

From your desktop, use an SSH tunnel to open the dashboard:

```bash
ssh -L 8080:127.0.0.1:8080 YOUR_SSH_USER@10.0.0.21
```

Browse to `http://127.0.0.1:8080`. If that port is already used on your desktop, choose a different local port in the SSH command. Do not remove the loopback restriction until authentication and company-scoped authorization are implemented.

### Smoke-test the worker

In pgAdmin Query Tool connected as `platform_owner` to `platform`, run:

```sql
INSERT INTO jobs.queue (kind) VALUES ('system.probe');
SELECT id, kind, status, completed_at FROM jobs.queue ORDER BY id DESC LIMIT 5;
```

Run the SELECT again after a few seconds. The newest job should be `done` with a completion timestamp. The dashboard refresh should reflect the counts. Check logs via `journalctl -u platform-worker -n 50 --no-pager`.

### Run the read-only eSocial inventory

Keep the original archive in a restricted directory accessible to the authorized operator, not the web service and not the source tree. On the app LXC:

```bash
/opt/platform/platform-web --inspect-zip /private/path/XML.zip
```

Expected aggregate observations from independently inspecting the supplied sample: 10 nested ZIPs, 1,756 XML files, 308 `evtRemun` files, 58 raw remuneration retifications. The inventory does not deduplicate, resolve receipts, or calculate totals. Its result contains counts only; XML names/contents and personal identifiers are not included. Unsupported encodings, malformed XML, ZIP limits and unsupported compression can cause rejection or invalid-file counts. The Rust implementation itself has not yet been executed on this sample.

## 4. Backup and recovery

Back up PostgreSQL independently of the application LXC. Example (on database LXC as root):

```bash
umask 077
install -d -m 0700 /var/backups/platform
runuser -u postgres -- pg_dump -Fc platform > /var/backups/platform/platform-$(date +%F).dump
runuser -u postgres -- pg_dumpall --globals-only > /var/backups/platform/globals-$(date +%F).sql
```

Copy backups to protected independent storage and test restoration to a separate instance. The globals dump can contain password hashes; protect it accordingly. Proxmox snapshots alone are not a replacement for PostgreSQL-aware backups. Later coordinate DB backups with original XML/report storage. The app itself can be rebuilt and redeployed independently.

## 5. Next milestones

1. Authentication (Argon2id, secure sessions, CSRF, rate limiting) and company-scoped permissions on every operation; HTTPS. Add audit log and dedicated worker credentials.
2. Central company/establishment registry, mapping of eSocial employer registration to the correct company.
3. Persistent eSocial ingestion: event ID + employer + receipt identity, acceptance status, exact retification/exclusion chains, duplicate handling and missing-event diagnostics. Separate monthly/annual payroll, preserve historical rubrics and quantities; validate actual units. Add transactionality, leases, retries and idempotency to real jobs.
4. Reference XLSX export covers the overtime report. Statutory payroll average methodologies remain separate.
5. Unattended imports and office-wide deployment, then progressive integration of other business modules.

## Documentation links

- PostgreSQL Debian package: https://packages.debian.org/trixie/postgresql
- pgAdmin APT: https://www.pgadmin.org/download/pgadmin-4-apt/
- Leptos Axum starter: https://github.com/leptos-rs/start-axum
- Cargo Leptos: https://github.com/leptos-rs/cargo-leptos
- SQLx: https://docs.rs/crate/sqlx/0.8.6

## Company and worker registry

Apply the additive registry migration as `platform_owner` before using the registry pages. From the project root, build the server, supply the owner's connection URL interactively, then start Leptos with the existing runtime configuration.

```bash
cargo build --features ssr --locked
read -rsp 'Owner DATABASE_URL: ' REGISTRY_OWNER_URL; echo
DATABASE_URL="$REGISTRY_OWNER_URL" target/debug/platform-web --migrate
unset REGISTRY_OWNER_URL
cargo leptos watch
```

- [Companies](http://127.0.0.1:8080/empresas) lists and searches companies, edits legal names, and adds or labels establishments. An employer CNPJ root has eight characters. Establishments use their full registration.
- [Workers and employment relationships](http://127.0.0.1:8080/departamento-pessoal/trabalhadores) searches by name, CPF or matrícula, filters by company and status, and opens records for review or manual correction.
- [Import worker registry](http://127.0.0.1:8080/departamento-pessoal/importar-trabalhadores) accepts the official eSocial Relação de Trabalhadores XLSX. Set the existing `ESOCIAL_IMPORT_DIR` to use the optional local picker. In this checkout the supplied workbook was found under `fixtures/Files/`. Select a workbook, review the company and establishment registrations, provide the legal name for a new company, then review the worker rows and proposed statuses. Choose **Atualizar revisão** after edits. **Confirmar importação** commits the adjusted proposal atomically. **Cancelar** discards it. The review expires after 20 minutes. Current registry statuses do not alter earlier payroll periods.

Use **Cadastrar pessoa sem vínculo** from Workers when only the identity is known. When the relationship is known but its matrícula is absent, create a separate relationship and leave the matrícula blank. The same CPF can have several independent relationships. Workbook rows originally missing matrícula keep their confirmed relationship when the same file is imported again, including after a matrícula is assigned. A changed workbook can require manual review.

The server limits registry uploads to 8 MiB compressed and 32 MiB expanded, with 500 worker rows, 160 worksheet columns, two concurrent parses, and eight pending reviews. The workbook is discarded after parsing. A missing row in a later import leaves the existing relationship intact.

Run the synthetic tests, native check, and browser build.

```bash
cargo test -p module-esocial --features registry-xlsx --locked
cargo test -p platform-web --features ssr --locked
cargo check -p platform-web --features ssr --locked
cargo leptos build --cargo-frozen
```

The PostgreSQL integration test requires an empty, migrated disposable database whose name starts with `registry_test`. Set `REGISTRY_TEST_URL` to its runtime URL and `REGISTRY_TEST_OWNER_URL` to its owner URL before running the test. It creates records and a trigger in that database.

```bash
cargo test -p platform-web --features ssr --locked --test registry_http -- --ignored
```

Run the private parsing regression locally with the absolute workbook path in `REGISTRY_PRIVATE_XLSX`. The test prints aggregate counts only.

```bash
cargo test -p module-esocial --features registry-xlsx --locked private_registry_aggregate -- --ignored --nocapture
```

## Persistent eSocial imports

Apply migrations through `0008_esocial_workspace.sql` with the database-owner migration command. Stop any existing import workers before migrating. From the project root, start the development web app and its import processor together:

```bash
cargo leptos watch
```

The watcher starts the import processor with the web app. `cargo leptos watch -- --dev` is also supported. Installed production services set `LEPTOS_ENV=PROD` and run their own worker service.

Development creates `./storage/esocial` locally with `0700` permissions and keeps it outside the private regression fixtures. The directory is ignored by Git. Set `ESOCIAL_STORAGE_DIR` in `.env` or the environment to override it. Relative paths resolve from the application's working directory. If earlier imports used another directory, keep that override to retain access to their source files. Stop any standalone development worker before starting the unified command. Point `ESOCIAL_IMPORT_DIR` at a separate read-only source directory if you need the server-file picker.

Production uses `/var/lib/platform/esocial` by default. Install or update the services with `sudo bash deploy/install-app.sh`. To override the managed directory, set an absolute `ESOCIAL_STORAGE_DIR` in the shared runtime environment. Provision a `0700` directory owned by `platform:platform`, outside served assets and fixtures, on a local filesystem that supports hard links. If the path is outside the systemd state directory, add a `ReadWritePaths=` drop-in for that path to both units, reload systemd, and restart both services. Preserve the configured path and retained files when upgrading. Already submitted batches stay in PostgreSQL until the processor connects.

Browser upload is the default in both environments, with no source-directory setting required. Set `ESOCIAL_IMPORT_DIR` only if you want the optional **Pasta do servidor** picker. It can point to a mounted SMB or NFS directory. Give the service account read and traverse access and mount the source read-only where possible. Files selected from the source are copied into managed local storage. An unavailable source hides the picker without blocking browser uploads.

Open [eSocial](http://127.0.0.1:8080/esocial/importar) under **Departamento Pessoal**. The workspace tabs lead to **Importar**, **Histórico**, **Consultar** and **Pendências**. Select or drop up to 50 ZIP or XML files, review their sizes and remove any unwanted files, then choose **Enviar lote**. The server stages browser uploads and confirms the entire selection before queuing any file. Server-directory selections are queued together. A submitted batch can contain several employers, event types and periods, including nested archives. Each file publishes independently and keeps its own result in the batch history. [Prévia de processamento](http://127.0.0.1:8080/esocial/previa) is available as a diagnostic action for temporary single-worker calculations.

Open [Histórico de importações](http://127.0.0.1:8080/esocial/importacoes) to review outcomes. The worker stores a publication summary in the same transaction as the effective results. The summary counts events from that source and reflects the database at publication time. Completed imports written before this summary was introduced offer an on-demand calculation from current database records. Results distinguish queryable monthly remuneration, pending resolutions, valid events without remuneration, and failures. The consultation link selects the company when the source identifies exactly one linked company.

Open [Pendências](http://127.0.0.1:8080/esocial/pendencias) to review unresolved events and remuneration. Where the company and person are known, confirm the intended relationship for one declared remuneration group. Resolution checks the company, CPF and source matrícula, when supplied. The report still includes the published remuneration while the relationship is unresolved. Separate declarations without matrícula stay distinct in consultation by relationship. Reconciliation issues involving missing references still require the relevant source event.

Use **Reprocessar importação** on a row with an available copy. This creates a new job linked to the previous row and reuses its retained source bytes. No storage duplicate is created. The worker rechecks the source digest and reconciles with previously published data. Migration 0006 only adds tracking fields and does not replay history. Files used only in the stateless preview must be supplied again.

Migration `0010_esocial_cadastral_registry` enables registry evidence from accepted S-2200, S-2205, S-2206 and S-2299 events and applicable S-3000 exclusions. Apply it through `--migrate` with the database owner, then restart the web application and import processor. New imports apply cadastral evidence automatically.

To recover an older retained archive, open **eSocial → Histórico** and choose **Recuperar cadastro do eSocial** on its row. This queues a linked recovery that verifies the retained file and updates the registry without replaying remuneration. A repeat is safe. Review conflicts and missing receipts under **Pendências**. An accepted S-2205 with a missing original can supply a provisional name, but the event stays pending and does not establish an employment relationship. A company without a registered employer identifier must be linked in the registry before recovering its evidence. If the managed source is missing, submit the original again.


| Setting | Default | Purpose |
| --- | ---: | --- |
| `ESOCIAL_JOB_UPLOAD_MAX_BYTES` | 256 MiB | Maximum uploaded or copied source size, up to 2 GiB |
| `ESOCIAL_JOB_STORAGE_BYTES` | 8 GiB | Managed file budget including reserved worker scratch |
| `ESOCIAL_JOB_WORKERS` | 2 | PostgreSQL-coordinated worker slots, from 1 to 4 |

Use the same settings across processes. Requests allow 16 KiB of multipart overhead and a 30-minute receive timeout. Imports are limited to 512 MiB cumulative expanded bytes, 50,000 entries, four nested levels, and 16 MiB per XML. Split and ZIP64 containers are rejected. Managed source objects are retained for replay. The storage budget rejects new requests when reservations reach capacity.

An archive can contain any number of employers or periods within the archive limits. The worker stages original events and their remuneration items, reconciles affected receipts with earlier imports, and publishes each source in one transaction. Reports read `esocial.effective_remuneration`. It preserves items with unresolved companies, workers or employment relationships. `esocial.remuneration_decisions` records pending, contested, excluded and superseded events. Employer-specific rubric classification remains a separate step.

Use this read-only diagnostic with the runtime database account to compare reconciled datasets and report totals. It returns aggregate counts and checksums without worker details. Both endpoints of the range are included. Append the employer registration type, registration number and eSocial environment when the database has more than one effective scope. The seven-rubric reference profile is used for this comparison.

```bash
cargo run --bin platform-web --no-default-features --features ssr -- --check-bulk-payroll 2026-01 2026-09
```

For an isolated benchmark, enqueue a fixture through the upload endpoint, run the worker once under GNU `time -v`, and read the corresponding `esocial.archive_imports` row. `worker_ms` covers source preparation, indexing and database writes after claim. `db_ms` measures timed snapshot metadata, batch transactions and finalization. GNU time reports process peak resident memory. Keep all confidential fixtures on the local machine.

To run the synthetic database test, set `INGEST_TEST_URL` to the runtime URL of an empty, migrated disposable database whose name starts with `ingestion_test`. Use a private temporary directory for `ESOCIAL_STORAGE_DIR`. The test covers submission without a competence, nested multi-period archives, events without competence, incomplete imports, cross-batch retifications, explicit recovery, and consultation without retained sources.

```bash
cargo test -p platform-web --features ssr --locked --test ingest_jobs -- --ignored
```

For the batch workspace integration test, point `WORKSPACE_TEST_URL` and `WORKSPACE_TEST_OWNER` at an empty, migrated disposable database whose name starts with `workspace_test`.

```bash
cargo test -p platform-web --features ssr --locked --test workspace_http -- --ignored
```

## Consultation of processed overtime

Apply the migrations through `0009_shared_rubric_catalogs.sql` using the database-owner command. Open [Consulta de horas extras](http://127.0.0.1:8080/esocial/horas-extras/consulta), select a registered company and choose a competence interval. Selecting a company leaves both dates blank. **Período disponível** lists each calendar year with effective remuneration and, when there are several, **Todo o histórico**. Any interval of up to 60 competences can also be typed, including one that spans several years. Nothing is consulted until both endpoints form a valid interval. It can group by CPF or employment relationship and optionally filter by current employment status.

Use **Gerenciar catálogos e perfis** to register a payroll-system catalog, set profile inclusions and associate the selected catalog and profile with a company and validity interval. Several companies can share that definition set. The initial **Horas extras e reflexos** profile is available for configuration. End an old company association before starting an overlapping one. To preserve a definition's historical applicability, close its validity period and add a new version. Deactivation makes the definition unavailable in calculations.

In **Importar rubricas de arquivo**, download the CSV template. Upload a UTF-8 CSV or an XLSX with named headers. `Código`, `Descrição`, and `Início` are required. Keep identifiers in Excel text cells and use `AAAA-MM` for validity. Both profile switches are optional as a pair. Use `Sim` or `Não` for each when setting them. Review and correct the rows before confirmation. Exact repeats leave confirmed definitions and rules intact. To replace conflicting data, edit the definition or its profile rule in the catalog explicitly. **Rubricas observadas no eSocial** shows employer evidence, including receipt metadata and S-1010 versions, and can prefill a form for confirmation. Explicit replay of retained imports can fill receipt fields added after their original import.

For any competence, temporary report switches take precedence over company exceptions, followed by the selected shared profile. Within each level an exact rubric table takes precedence over a generic table. Any rule without both decisions remains unclassified. The diagnostic **Perfil da planilha de referência** is explicitly selected and uses its own seven-code profile. Its default additional percentage is 4.5%. Company-profile reports can also use an entered percentage. Both apply the percentage to accumulated considered value. Reports use published data and can be recalculated after saving rules without processing the original files again.

The default **Meses do calendário, inclusive** counts both endpoints in the divisor. January to September covers nine competences, and December to September covers ten. Select **Meses decorridos** in **Filtros avançados** to divide December to September by nine. Both methods divide a single month by one and both include the selected endpoints in remuneration totals. The applied filters show company-wide payroll availability. In worker details, an absent rubric in a covered month shows zero. A month without effective remuneration shows a dash. Expand **Ver todos os itens originais** to see individual source items, even those outside the profile.

Historical consultation starts with all current employment statuses. Use **Filtros avançados** to explicitly limit the report by current status. **Limpar filtros** restores the defaults for the selected company and period, and **Filtros aplicados** describes the displayed result. Review uncovered rubrics by code, table and competence in **Rubricas a revisar**. Worker details distinguish months outside known relationships from expected remuneration gaps.

Use **Exportar XLSX** on a result to download all workers matching its applied filters. The export reads a fresh, read-only database snapshot and records the interval, coverage, exact submitted filters, and generation time in **Leia-me**. Original values and quantities remain numeric, identifier cells remain text, and **Rubricas** controls the worksheet formulas. **Percentual** uses the accumulated monetary value. A worker worksheet's **Cobertura** column identifies zero-filled rows and missing source data. The export runs on the server and builds the attachment in memory. Keep downloaded files under the ignored `fixtures/` directory when using them for local comparisons.

To compare the published consultation with the private workbook, run the local, read-only check with the runtime database account.

```bash
ESOCIAL_REFERENCE_XLSX=fixtures/private/referencia.xlsx \
ESOCIAL_REFERENCE_COMPANY_ID=YOUR_COMPANY_ID \
cargo test --locked -p platform-web --features ssr --lib compare_private_reference_workbook -- --ignored --nocapture
```

The check recognizes the reference headers **Competência**, **Cód. rubrica**, **Horas**, **Valor (R$)**, **Valor considerado (R$)** and **Horas consideradas**, including common aliases. Save the workbook with calculated cells before running the check. A worker sheet can identify its CPF in a column or a labeled cell. If the workbook omits CPFs, set `ESOCIAL_REFERENCE_SHEET_MAP` to a local tab-separated file containing the one-based workbook sheet number and CPF on each line. Keep that mapping under the ignored `fixtures/` directory.

The default comparison uses the reference profile. Set `ESOCIAL_REFERENCE_MODE=company` to use the persistent company rules. The optional `ESOCIAL_REFERENCE_CATALOG_ID` and `ESOCIAL_REFERENCE_PROFILE_ID` mirror the explicit consultation filters. Set `ESOCIAL_EXPORTED_XLSX` to a downloaded workbook to compare both files directly without a database connection. Use equivalent intervals, rates, filters and CPF grouping for a reference comparison. `ESOCIAL_REFERENCE_RATE` optionally overrides the fraction of 0.045 in database mode. Differences include worksheet and row locations, expected and actual numbers, and the difference. Formula and numeric issues are separated from coverage and layout notes. The checker reports unrecognized worker worksheets explicitly and identifies consolidated layouts it cannot compare.

For SQL integration checks, point `CONSULTATION_TEST_URL` and `CONSULTATION_TEST_OWNER` at an empty disposable PostgreSQL database named with the `consultation_test` prefix and apply the migrations as its owner.

```bash
cargo test -p module-esocial --features registry-xlsx --locked
cargo test -p platform-web --features ssr --locked --test consultation_http -- --ignored
```
