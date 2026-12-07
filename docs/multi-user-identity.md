# Platform identity and access

## Implementation baseline

The feature worktree was created from `esocial-audit-corrections` at `13770ff`. This commit was absent from main at `2b9e3d1`. The separate worktree leaves the existing presentation changes on main intact. The worktree uses the existing Cargo target directory. Apply migration `0011_platform_identity.sql` only to the disposable test databases until the owner approves a controlled deployment.

The RustCrypto Argon2id implementation produces salted PHC password hashes. Session cookies use opaque OS-random tokens. PostgreSQL stores SHA-256 digests for sessions and enrollment/reset codes, and tracks credential version, revocation and deadlines. PostgreSQL throttles attempts per account and source, and a process semaphore bounds memory-hard operations. The initial idle and absolute limits are 60 minutes and 12 hours. Password updates invalidate outstanding codes and revoke existing sessions before issuing a new one. Account updates and administrator recovery are serialized to protect the final recoverable administrator. [RustCrypto Argon2](https://docs.rs/argon2/0.5.3/argon2/) · [OWASP session management](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html)

The web server supports native HTTPS, explicit plaintext HTTP for isolated development or testing, and a trusted loopback proxy. Direct modes use the socket peer for access checks and rate limiting. The plaintext mode uses separate cookie names and session token digests. Proxy mode checks a private authenticated proxy header and accepts a single forwarded source IP from the configured proxy. The proxy must replace client-supplied forwarding and proof headers. Browser mutations require the exact configured Origin. The session CSRF cookie is scoped to the host, marked SameSite Strict and checked against the stored digest. Enrollment and login also compare the form token with a pre-login cookie. Sensitive responses use `Cache-Control: no-store`. [Transport configuration](remote-development.md) · [OWASP CSRF guidance](https://cheatsheetseries.owasp.org/cheatsheets/Cross-Site_Request_Forgery_Prevention_Cheat_Sheet.html)

## Permission matrix

| Permission | Grant |
| --- | --- |
| `users.manage`, `companies.create`, `people.identity`, `rubrics.manage`, `audit.read`, `editing.revoke` | Global Administrator template. Editing revocation is reserved for the collaboration milestone. |
| `companies.access`, `registry.read`, `payroll.read`, `imports.history` | Administrators can read across all companies. Operator and Viewer assignments cover specific companies. |
| `registry.write`, `payroll.export`, `imports.submit`, `imports.replay`, `relationships.resolve` | Administrators can perform these operations across all companies. Operator assignments cover specific companies. |
| `legacy.maintenance` | Separate global Maintenance grant. Existing operations that cannot discover their scope before enqueue are available only under the existing loopback perimeter to an Administrator with this grant and effective import rights for every registered company. The database owner still approves each retained source before publication. |

Migration 0015 gives the global Administrator role access to business data across existing and future companies. A worker relationship can be edited under the assigned company. Changing the shared person requires the global identity permission. Posted IDs identify candidate resources. PostgreSQL relationships and employer registrations determine access.

## HTTP and service coverage

All protected routes enter through the trusted HTTPS ingress, use revocable session lookup, and enforce Origin and CSRF for mutations. Unknown paths and unregistered server functions are denied by the platform policy.

| Entry point | Permission and resource checks |
| --- | --- |
| `/entrar`, `/ativar-conta` | Anonymous entry forms protected by Origin, pre-login cookie and form token. Rate-limited secret verification. |
| `/sair`, `/conta/senha`, `/conta/sessoes` | Authenticated session. Password verification or own-account scope as applicable. |
| `/administracao`, `/administracao/usuarios` | Global user administration, with a recently issued session for mutations. Company assignments explicitly target an internal company ID. |
| `/administracao/auditoria` | Global audit permission. Administrators can read company-scoped events across their effective company scope. |
| `/ajuda` | Static first-login and account guides with fictional examples. |
| `/`, `/api/platform-status` | Session. Dashboard queries restrict companies to grants and job counts to owned batches with scoped completed results. |
| `/empresas`, `/departamento-pessoal/trabalhadores`, `/api/registry/{companies,workers}/search` | Company registry read. SQL constrains companies before applying search and limits. |
| `POST /api/registry/companies` | Global company creation or registry write for the existing company. Employer and establishment binding still validate canonical ownership. |
| `POST /api/registry/workers` | Company registry write. Company matches the validated employer, relationship belongs to that company and shared identity is guarded separately. |
| `/api/registry/people`, `/api/registry/people/search` | Global shared identity permission. |
| `/departamento-pessoal/importar-trabalhadores`, `/api/registry/files`, `/api/registry/previews` and its draft review, confirmation and cancellation | Shared identity permission. Drafts bind user and session and expire. Review and confirmation validate existing company scope or independent company creation rights. |
| `/esocial/horas-extras/consulta`, `/api/esocial/consulta` and its companies/competences endpoints | Company payroll read. Reports use a company-scoped snapshot. |
| `POST /api/esocial/consulta/exportar/xlsx` | Explicit company export grant checked before snapshot and again before returning the workbook. Success is audited. |
| `/esocial/rubricas`, its CSV template and `/api/esocial/rubricas/…` | Global rubric administration. Company routes also check company grant. Catalog links are filtered by granted companies. The common catalog/profile picker can be read by payroll users. Import drafts bind user, active session, catalog and TTL. |
| `/esocial/pendencias`, `/api/esocial/pendencias`, and its relationship lookup and resolution | Company relationship-resolution scope applied to inventory and writes. The supplied source and vínculo must match authoritative company and person. Unknown company records await administrative review. |
| `/esocial/importar`, `/api/esocial/import-jobs/*` intake, local source listing, upload, draft creation/confirmation/cancellation | Explicit privileged Maintenance scope until discovery-time and publication-time actor checks exist. Draft operations verify owner user, active session and draft lifetime. |
| `/esocial/importacoes`, `GET /api/esocial/import-jobs`, `GET /api/esocial/import-jobs/{id}/publication` | Company history permissions. Pre-publication rows are visible to their submitter. Published details require grants over every authoritative employer found in the source. Unknown company documents prevent ordinary publication-detail access. |
| `/api/esocial/import-jobs/{id}/{retry,reprocess,cadastral-backfill}` | Maintenance plus owner checks for unpublished retry or independently granted replay rights across the completed source. Operations audit the real queue job ID in the transaction. |
| `/esocial/previa`, `/api/esocial/files`, `/api/esocial/preview` | Maintenance. The preview remains a separate transient diagnostic service. |
| `/health/live`, `/health/ready`, `/pkg/…` | Infrastructure endpoints and compiled public assets. Restrict detailed readiness to the internal perimeter. |

Registry and rubric changes, account changes, batch transitions, report exports and recovery requests write to `audit.events`. The approved worker-publication attribution design is a later phase. The runtime role has INSERT and SELECT only on the ledger. Retention is manual pending an approved policy. Audit details contain internal targets and outcome codes and omit uploaded contents, tokens and personal payroll identifiers.

## Provisioning and local HTTPS

1. In an isolated database, run the existing `--migrate` command as `platform_owner`. Use the interactive owner password workflow for a separately authorized deployment. Run the web service and the application administrator console using the restricted runtime role.
2. For optional proxy mode, set `PLATFORM_TRANSPORT=proxy` and generate a private proxy proof with `openssl rand -hex 32`. Store it in separately protected web and proxy configuration. Configure `PLATFORM_AUTH_ORIGIN`, `PLATFORM_TRUSTED_PROXY` and `PLATFORM_PROXY_SECRET`. These settings are server-side only. Keep both proxy and backend bound to loopback for this setup. Use the dedicated [LAN development launcher](remote-development.md) for authorized desktop access. The proxy must set the configured Host, `X-Forwarded-Proto: https`, a single `X-Forwarded-For` sourced from the accepted connection and `X-Platform-Proxy-Proof`. Strip the incoming versions and `Forwarded` and `X-Forwarded-Host`. Never log proof or cookie headers.
3. From a private interactive server terminal run `cargo run --bin platform-web --no-default-features --features ssr -- --provision-admin ana.exemplo`. Deliver the displayed one-use code over a private channel. The operator opens `/ativar-conta`, sets a passphrase and signs in at `/entrar`. The command refuses a second first-administrator provision.
4. To recover a known administrator, restrict console access and run the same command with `--recover-admin ana.exemplo`. Recovery revokes existing sessions and produces a new short-lived code. Record the console incident and confirm the operator identity separately. Protect enrollment outputs and keep them out of shell transcripts and service logs.

For isolated browser testing, `scripts/test-auth-browser.mjs` accepts an HTTP or HTTPS application origin, a local Chromium debugging endpoint, a first administrator enrollment code and a disposable `identity_test` database with two fictional companies. Set `IDENTITY_TEST_DATABASE` to `identity_http`, `identity_https` or `identity_proxy` for separate runs. Set `IDENTITY_TEST_PG_PORT` if the database uses a port other than 55489. The script uses two independent browser contexts. Set `IDENTITY_TEST_UI=1` to exercise a hydrated registry form and `IDENTITY_TEST_RELOAD=1` when testing a live watcher.

## Collaboration and worker plan

Derive editing leases from authenticated user, session and per-form actor token. Use PostgreSQL guard rows with a monotonic fence and database-clock expiry. Add record versions to mutable aggregates. Use one short transaction to recheck grants, guard owners and expected versions, apply edits, and append audit facts. Generate idempotency keys per authenticated operation and company to deduplicate retried creates. Build conflict handling into each repository instead of holding SQL connections open during human edits.

Extend the current queue's existing state with owner, submitting user, authorized employer scopes and attempted publication identity. Workers validate all discovered employers from source documents. They recheck grants at publication, including after revocation while the request was queued. Give the worker its own limited service identity and audit it alongside the initiating user. Use source-atomic publication and the existing per-job locks. Retain broad serialization until safe employer/environment and shared-person guard ordering is verified.

Expose separate statuses for waiting for editing, waiting for authorization, manual review and processing failure. Waiting for a human editor leaves automated retry budgets intact. Resumption re-evaluates current versions and grants. The shared processing center extends existing history, with ownership, scoped results and recovery actions. This phase leaves those queue and collaboration changes for approval.

## Deployment gates and rollback

The default production proxy backend stays loopback-only. Require recent password authentication for sensitive administration. Add publication-time scope checks and concurrent editing acceptance. Approve proxy, account recovery, sensitive audit access and retention policies. Benchmark authentication and rehearse backup and private storage restoration.

To roll back, keep ingress restricted and stop user mutations. Drain or suspend workers safely depending on the failure. Preserve additive schema and audit records. Use a reviewed compatible authenticated build or keep affected services disabled. Reverting to an unauthenticated binary must never leave it behind the office ingress. For a restored database, invalidate restored sessions and short-lived credentials before reopening restricted access.

### Local proxy example

Use a local certificate trusted by the development browser. Substitute your local certificate and private key paths and pass `PLATFORM_PROXY_SECRET` to both processes through protected configuration. The payroll application still listens on loopback internally.

```caddyfile
{
    admin off
    auto_https disable_redirects
}
https://localhost:8443 {
    bind 127.0.0.1
    tls /private/development.crt /private/development.key
    reverse_proxy 127.0.0.1:8080 {
        header_up Host localhost:8443
        header_up -Forwarded
        header_up -X-Forwarded-Host
        header_up X-Forwarded-Proto https
        header_up X-Forwarded-For {remote_host}
        header_up X-Platform-Proxy-Proof {$PLATFORM_PROXY_SECRET}
    }
}
```

Restrict the proxy's configuration and autosave paths to the service account. Never enable request-header logging for either process.

### Accepted local authentication model

The office accepts the residual risk of a stolen current password. The approved controls are administrator-managed local accounts, strong passwords, Argon2id, throttling, revocable PostgreSQL sessions, HTTPS and restricted network access. Protect console and password recovery channels. MFA and external identity services are outside the platform scope.

## Change inventory

| Files | Responsibility |
| --- | --- |
| `migrations/0011_platform_identity.sql` | Additive authentication, permission, audit and import-draft ownership schema. |
| `src/auth/` | Password and token operations, persistent sessions, proxy checks, route policy, account management and audit. |
| `src/main.rs`, `src/app.rs`, `src/lib.rs` | Platform router integration, restricted console entry points, scoped dashboard and account navigation. |
| `src/registry_http.rs`, `src/registry_http/` | Scoped company and worker searches, canonical registry mutation authorization, authenticated XLSX review and transactional audits. |
| `src/rubric_http.rs`, `src/pending_http.rs` | Shared rubric permissions, session-owned rubric drafts and company-scoped relationship resolution. |
| `src/consultation_http.rs`, `src/consultation_http/repository.rs` | Company-scoped consultation, metadata and XLSX export authorization. |
| `src/ingest_jobs/{http,batches,repository}.rs` | Existing HTTP intake, job details, replay authorization, batch ownership and audit hooks. |
| `style/main.css`, `docs/pt-BR/acesso.html` | Account screens, contextual help and accessible forms. |
| `tests/support/identity.rs`, `tests/*_http.rs`, `tests/ingest_jobs.rs` | Fictional identities and authenticated tests of the existing registry, consultation and import entry points. |
| `scripts/test-auth-browser.mjs` | Two Chromium contexts against the normal HTTPS server with a disposable test database. |

## Proposed collaboration implementation sequence

1. Define the immutable resource keys and the aggregate boundaries for shared people, companies, establishments, relationships, catalogs, definitions and profiles. For multi-record operations, acquire guards in stable key order and include shared persons even when their relationships belong to distinct companies.
2. Introduce a guard per resource and monotonic edit fence. Claim under a short transaction. Bind the lease to user, session and a random per-editor token. Renew by heartbeat only for the active fence, using database time. Release or let it expire after a browser crash. Audit administrative revocation and advance the fence.
3. Add versions to editable records and aggregates. Recheck current authorization and credential validity, the guarded lease, the fence and each expected version in the mutation transaction. Return distinct edit-in-progress and stale-version responses. Preserve unsaved edits in the page while the operator reviews fresher data. Apply the same checks to XLSX confirmations and automatic cadastral changes.
4. Make concurrent creates transaction-safe with existing canonical identity constraints and scoped idempotency keys. Store request digests and result references with successful writes. Retried requests require current authorization to see the previous result.
5. Extend the existing `jobs.queue` with a common actor and ownership contract while retaining eSocial's current retry and publication state. Re-evaluate employer and environment scope after discovery, and recheck it at the publication boundary. Give each worker an independent service principal and record both initiating and publishing actors. Exercise cross-company archives and shared-person conflicts before reducing any global lock.
6. Expose processing history with distinct outcomes for `Aguardando edição`, `Aguardando autorização`, `Revisão necessária` and `Falhou`. A job blocked by editing retains staging and its automatic failure attempt budget. On resumption, check the newest record versions, authorizations and reconciliation inputs. Preserve complete source-level publication and cover crash points before, inside and after the final transaction.

## Verification record

- The pre-change native baseline at `13770ff` ran 42 eSocial module tests, 31 platform tests and seven stateless HTTP tests successfully. The feature worktree passed the same native suites and the WASM hydration compilation check.
- Migration 0011 and the earlier migrations applied as `platform_owner` on the isolated PostgreSQL 17 cluster. Four database-backed regressions passed using the restricted runtime account and separate fictional databases. They exercised report snapshots and exports, registry rollback and review, batch publication and relationship resolution, and queue replay, recovery and idempotency.
- Two Chromium contexts used the normal application behind a loopback HTTPS proxy. The check covered generic login errors, rate limits, rotation, expiry, password updates, logout, revocation, account disabling, token reuse, concurrent administrator demotion, scoped dashboard and API results, forged record access, cross-company exports and draft/job access. Direct forged proxy headers and foreign Origin requests returned 403. An audit insertion failure rolled back account creation. Runtime audit mutation privileges were verified as absent.
- LibreOffice independently recalculated fictional exports and a fictional reference workbook. Correct formulas agreed with cached results and the deliberately corrupted controls produced differences.
- The private read-only XML-to-reference XLSX run compared 1,953 data rows in each of four settings and found zero differences. It used the locally retained archive and the approved reference specification. The live payroll database was outside this validation.

For the Rust and workbook checks run `scripts/verify.sh` with the shared Cargo target. The four PostgreSQL tests are ignored by default. Inspect their test files for the explicit disposable connection variables and use `cargo test --features ssr --test SUITE -- --ignored` on a fresh migrated database for each suite. The Chromium driver needs Node with WebSocket support, `IDENTITY_TEST_ORIGIN`, `IDENTITY_TEST_CDP`, `IDENTITY_TEST_ENROLLMENT` and `IDENTITY_TEST_PG_SOCKET`. Its fixture guards require the local `identity_test` database on the private test socket and the loopback debugging endpoint.
