# Phase 2.1 identity remediation

This record describes Phase 2.1. See [Phase 2.2 security boundaries](identity-phase22.md) for the current configuration and publication controls.

This work is based on audited commit `ccdfb51`. Keep access restricted to loopback and stop existing worker binaries before applying 0012 in any later approved rollout. Financial arithmetic, normalization, effective views and reconciliation rules are unchanged. Keep collaborative leases and the full durable actor and employer authorization model in their approved later phases.

## Finding and mutation inventory

| Finding | Implementation and guarantee | Remaining exposure or dependency |
| --- | --- | --- |
| A01 — Transaction ordering | `src/auth/transaction.rs` and 0012 introduce ordered PostgreSQL authorization locks. Account administration, grant changes, login rotation, logout, session revocation, password changes and reset use the same subject protocol. Registry company, relationship and person writes and draft operations, rubric catalog/profile/assignment/exception writes and review, pending resolutions, legacy intake/staging/retry/replay, and export audit revalidate authorization in their scoped transactions. | There is no application lock around human editing. Future leases and optimistic versions still need a shared resource protocol. Owner DML outside the application can deadlock under opposite row order; PostgreSQL aborts a conflicting transaction. Use controlled maintenance windows for bulk owner DML. |
| A02 — Legacy publication | `src/ingest_jobs/{http,batches,repository}.rs` keeps writes behind Maintenance, user management and submit access across the registered inventory. No web actor can authorize publication. Migration 0012 defaults all queued imports to a hold until the database owner reviews and records the exact retained digest. The worker checks that approval before claim and holds its row through publication. A removed approval observed at finalization returns the attempt to the queue without charging that attempt. | Legacy jobs lacking a retained hash cannot run automatically. The owner must review immutable retained bytes and all parsed employer identities. Retain unattributed jobs and their historical records. Phase 4 must persist initiating actor and verified company scopes and integrate live workplace permission checks into worker publication. |
| A03 — Rubric lifecycle | `src/rubric_http.rs`, shared preview type and client carry a revision. Review/cancel/confirmation reload owned state under the catalog transaction lock. Confirm rechecks expiration and writes the business changes, ledger and response record atomically. An identical retry by the original authorized session reads the persisted result. | Unconfirmed drafts remain memory-only and are discarded on restart. Confirmed receipts require retention policy. Multi-process review needs a shared draft store if introduced later. |
| A04 — Shared identity disclosure | Registry canonical CPF, employer and establishment conflict paths use a common administrator referral message when another resource is implicated. Canonical normalization, ownership checks and uniqueness remain in place. | A user able to submit a candidate identity can still observe through the outcome that it requires review. A formal private resolution queue is outside this phase. |
| A05 — Audit and database privileges | 0012 classifies events as platform, unknown or company-scoped. The audit reader requires access to every company in the scoped event and excludes unknown scope. Prior rows get only provenance-supported classification. `deploy/db-worker-grants.sql` lists direct worker grants without authentication or audit schema access. The worker entry point requires a separate login. | The web role retains some legacy database grants. Worker publication attribution and multi-company job scope write paths are Phase 4. Runtime append permission still trusts the web process to create accurate events. |
| A06 — Login and rate limiting | Argon2id v19 parameters are explicit. Existing verification rejects passwords over 1,024 bytes, rehashes a supported prior parameter set only after valid login, and keeps the four-slot blocking cap. Rejected bucket acquisitions roll back all increments. | Shared addresses and sufficiently many permitted attempts can still reach global limits. Production capacity benchmarking remains useful for setting policy. |
| A07 — Browser and perimeter | Requests require an independently submitted per-session proof in the CSRF header or authenticated form body, plus configured Origin. Entry forms retain their earlier independent challenge. The dashboard POST is read-only. Proxy-marked detailed readiness is denied. Existing no-store and loopback enforcement remain. | Shared catalog/profile options and authorized administration directory metadata remain visible as documented shared operational data. Keep confidential labels out of shared catalogs. Reverse-proxy configuration remains a deployment trust boundary. |

A01, A03, A04 and A07 have implementation changes for the reported defects. A02 is contained through maintenance approval pending Phase 4. A05 introduces enforceable visibility and separates the worker login, with publication attribution deferred. A06 hardens the local authentication path and retains operational limits on shared-address traffic.

## Authorization linearization and lock order

Use default PostgreSQL READ COMMITTED for protected write transactions. An administrative invariant transaction first takes the existing admin advisory key. Next acquire the shared permission-definition gate, then actor and any affected subject advisory keys in sorted order. Acquire business locks after these keys. Registry and rubric writes use their existing lock namespaces. Publication takes its approval row before the publication/reconciliation lock. When publication needs registry changes it takes the registry lock after publication. HTTP handlers do not acquire the publication and registry locks in reverse order.

The linearization point is the live original-session and scoped permission check under the held authorization keys. Keep the keys through commit and audit insertion. A grant or session invalidation that commits first is visible to the next write-side check. If a write wins the guard, invalidation waits through its commit. Permission-definition database triggers take the exclusive variant of the shared gate. Subject triggers cover direct grant DML, credential/account changes, revocation and reduced deadlines. Ordinary heartbeat extensions do not use the subject lock. Different subjects acquire independent keys. Report generation, password hashing and upload streaming occur outside protected write transactions. Staged multipart uploads use an anonymous temporary file before authorization is rechecked and the batch is locked.

## Legacy maintenance and future publication

Review both the content digest and employer scope through the approved restricted maintenance procedure before a database owner inserts the per-job approval. A replay is a new job and needs review. Treat all old or unknown owners as unattributed. Keep those jobs held and retain state, sources and reconciliation records. No browser action can create the owner-only approval. Never populate approvals in bulk or solely from a source filename. Do not run an older binary as a worker on an upgraded database.

For a future authorized maintenance window, use this procedure:

1. Stop legacy worker binaries and use a restricted owner console. Choose a specific queued job and locate its retained managed file. An old job without a retained source hash stays held.
2. Review the XML event employer identities against the authorized maintenance request. For mixed archives, review all employers, including entries inside nested archives. Keep this inspection and its evidence in the restricted maintenance environment. Record the operator, job ID, authorized scope and decision in the operational record.
3. Hash the retained bytes using `sha256sum`. Use parameterized values when authorizing the reviewed job. The insert must match exactly one queued job and the verified digest. A zero-row result means the operator must investigate before releasing any work.
4. Confirm the job outcome in import history. To withdraw approval, remove the approval as the database owner. If the publication transaction has already acquired its approval row and commits first, keep the completed publication as historical state.

```sql
INSERT INTO jobs.legacy_publication_approvals (job_id, source_hash)
SELECT q.id, i.source_hash
FROM jobs.queue q JOIN esocial.archive_imports i ON i.job_id = q.id
WHERE q.id = $1 AND q.status = 'queued' AND i.source_hash = $2
ON CONFLICT (job_id) DO NOTHING;
```

In Phase 4, logout and natural session expiry leave submitted work intact. Account disabling or loss of required company/employer permissions holds affected work when staging or publication can no longer authorize it. Editing and authorization holds do not spend ordinary retry allowances. Co-ordinate final authority decisions with the existing transactional event publication and job outcome. Use the existing queue and keep the original reconciliation implementation.

## Operations and documentation

Provision `platform_worker` as a restricted login with no inherited admin memberships. Run the supplied grants as the schema owner after 0012. Set `PLATFORM_WORKER_DATABASE_URL` in the protected worker environment file and development environment when running a combined server and worker. Keep the systemd host restriction and existing managed-storage controls. The existing units share an operating-system account. Separate PostgreSQL credentials limit SQL authority but do not isolate processes that share that account. Use separate service identities before relying on process-level isolation. Deployment remains unchanged.

Permit only the loopback proxy and the configured HTTPS origin. Strip client forwarding and proof headers, supply trusted replacements, and exclude detailed readiness from the public proxy route map. Keep cookie, CSRF, Authorization, passwords, enrollment and reset request bodies, challenge response bodies and the proxy proof out of request logs and traces. Keep sensitive pages and downloads non-cacheable. Keep compiled assets separate from managed source storage.

Administrator-managed local passwords, Argon2id, throttling, revocable sessions and restricted HTTPS are the approved design. The office accepts the residual risk of a stolen valid password. MFA and external identity providers are outside the roadmap and rollout criteria.

## Verification

Run `cargo test --features ssr --test auth_transactions -- --ignored` on a new disposable PostgreSQL database after applying 0012 and the restricted worker grants. Supply `AUTH_TEST_OWNER`, `AUTH_TEST_URL` and `AUTH_TEST_WORKER` for the disposable roles. The suite observes database lock waits and verifies stored business state, audit records and job attempts. Existing synthetic queue tests explicitly approve generated source bytes through their disposable owner. Run the existing `scripts/verify.sh`, the four opt-in database suites, and the two-context HTTPS browser script. Keep private source validation distinct from actual PostgreSQL and XLSX regression.

### Executed checks

| Finding or regression | Evidence |
| --- | --- |
| A01 authorization ordering | PostgreSQL barrier tests observed a real advisory-lock wait and asserted business rows and ledger rows. Revocations that win prevent the write. A write that wins remains recorded and a different actor makes progress while the contended actor waits. The barrier tests exercise revocation, a company grant removal, disabling, credential-version change and a role-permission removal. They operate on persisted state directly. HTTPS route tests separately exercise account and session administration. |
| A02 queue containment | An unapproved job stayed queued with zero attempts when the restricted worker ran. The restricted worker also completed an owner-approved fictional payroll job in one attempt. The synthetic ingestion regression exercised reconciliation and restart behavior. |
| A03 draft lifecycle | Two independent Chromium contexts exercised session ownership and concurrent confirmation. The same confirmation returned the persisted response with one change and one success audit. Confirmation racing cancellation produced a single terminal outcome. A PostgreSQL lock barrier forced expiry before confirmation resumed, and no rubric, audit entry or receipt was committed. |
| A04–A05 isolation and audit | Registry and workspace HTTP suites ran on disposable databases. The HTTPS test verified that unknown scope is hidden and multi-company scope requires all company grants. Its audit rejection test verified transactional rollback. The restricted worker role had queue access and lacked authentication and audit schema access. |
| A06–A07 browser and session controls | Two independent Chromium contexts used the loopback HTTPS proxy. Authentication, credential and session rotation, account disabling, throttling, reset, expiry, forged forwarding and CSRF rejection were exercised. A controlled 16-attempt concurrency test admitted exactly eight attempts for one login and verified that denied attempts did not consume the shared address budget. |
| Integration | Formatting, native compilation and WASM hydration checks passed. The native suites passed 42 eSocial module tests, 31 application unit tests and seven HTTP tests. LibreOffice also recalculated the three fictional workbooks with zero numerical differences and detected each corrupted control. Consultation and XLSX, registry, workspace and ingestion opt-in suites passed on separate disposable PostgreSQL databases with fictional data. The migrations through 0012 were applied to disposable PostgreSQL only. A separate upgrade from 0011 preserved a fictional company, a queued legacy job and all three audit rows. The upgrade assigned the expected platform, company and unknown scopes and created no legacy approval. |
| Private financial check | The local January–September source-to-reference validator passed for all four tested profile and divisor configurations, each over 1,953 rows. This check used the existing validator binary. The real PostgreSQL-to-API-to-XLSX comparison was not rerun. No live database was accessed. |

### Route authorization inventory

| Entry point | Gate and resource validation |
| --- | --- |
| SSR pages and `POST /api/platform-status` | Session and applicable page permission. The dashboard counts are company-scoped and its server function is read-only. |
| `/entrar`, `/ativar-conta` | Configured origin, separate entry CSRF challenge, bounded parsers and database throttling. Activation locks the credential subject and consumes the single-use challenge in the credential transaction. |
| `/sair`, `/conta/senha`, `/conta/sessoes` | Original session and independent form proof. Writes guard the actor before modifying credentials or sessions. |
| `/administracao/usuarios`, `/administracao/auditoria` | Global user-management or audit grants respectively. User mutations lock both subjects when applicable and preserve the recoverable-administrator invariant. Ledger reads enforce its explicit scopes. |
| `/api/registry/{companies,workers,people}` and search paths | Scoped reads. Writes check the authoritative company and, for shared identity edits, the requisite global permission and linked company access after the registry lock. |
| `/api/registry/{files,previews}` and preview detail and confirm paths | Restricted source access. Draft scope, session ownership, and current grants are checked for existing draft operations. Confirm verifies the reviewed revision in its registry transaction. |
| `/api/esocial/preview`, `/api/esocial/files` | Existing restricted, stateless diagnostics. No persistent import admission or publication. |
| `/api/esocial/rubricas` and catalog, profile, company, and review subroutes | Global catalog administration for catalog writes and draft lifecycle. Company relation and exception writes additionally authorize the company where applicable. Observed rubrics and company data retain scoped reads. The CSV model carries no business data. |
| `/api/esocial/consulta` and its competence, company, and XLSX paths | Authoritative company grants for consultation and separately for export. Export computation runs outside the write transaction and its audit transaction revalidates the original session and export grant before returning a workbook. |
| `/api/esocial/pendencias` and linkage subroutes | Company-scoped reads and a guarded resolution transaction checking the resource under the publication lock. |
| `/api/esocial/import-jobs` and batches, files, retry, reprocess and cadastral backfill | Maintenance admission for legacy writes. Retry and replay resolve the original job scope in the mutation transaction. History and publication details retain job visibility rules. No browser approval endpoint exists. |
| `/health/live`, `/health/ready` | Minimal liveness. Detailed readiness remains local and is also rejected with proxy identifiers. |
| Initial administrator console, durable worker | Local operator provisioning preserves the administrator invariant. The worker requires its own database principal and an owner-reviewed source before it can claim or publish a legacy job. |

### Independent review and rollout

Keep Phase 3 and Phase 4 on hold for independent review. The barrier suite tests the transaction protocol directly. The browser suite exercises the real administrative forms, including competing demotions. It does not repeat every barrier ordering through an HTTP handler or stage a worker approval withdrawal mid-parse. A real payroll database was never used to exercise the new permissions. The web and worker roles were tested with fictional data.

In an approved rollout, stop old workers first, apply 0012 with the owner, run the separate worker grants and bring up the updated loopback services. Roll back by stopping the worker and restoring the prior services only under restricted maintenance access. Keep the additive schema, ledger and historical payroll intact. An older worker does not enforce the new approval boundary and must remain stopped.
