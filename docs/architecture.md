# Architecture decision record 001

Status: accepted for initial design, not production deployed.

- Modular monolith, Rust for shared types, domain logic, server and interactive WASM frontend; CSS and SQL for styling and persistence. Root package is the Leptos/Axum server, with feature-gated native dependencies, and separate Cargo workspace members for platform-core and module-esocial.
- Separate database LXC (PostgreSQL 17 with pgAdmin web). No Postgres dependency on the application LXC lifecycle. PostgreSQL cluster may host other applications using their own databases and roles.
- Native systemd deployment initially rather than Docker-in-LXC. Same binary provides web service, probe worker, migration command and read-only inspection. Can containerize later without changing the DB topology.
- Shared companies and jobs in distinct schemas. Other schemas/modules introduced with migrations when they become functional. PostgreSQL remains authoritative; original files stored separately when ingestion is added.
- Owner role is only for migrations/admin; restricted runtime role for bootstrap. Future production requires company-scoped authorization, independent worker role, secure sessions, TLS and immutable audit records.
- Initial XML inventory uses roxmltree rather than quick-xml because each XML is bounded and tree traversal makes the wrapper structure simple to inspect. No file extraction, DTD disabled, nested depth and expanded-byte limits. Real ingestion will require accepted receipt validation, stronger resource controls and schema/version handling.
- Real ZIP/XLSX must not be committed to Git or embedded in code. Tests use synthetic inputs; private regression tests run on the authorized server.

## Decision 002 — Registry-first workflow

- Shared platform data lives under `core`. An internal company ID identifies the company in the database. The employer's registration identifies it in eSocial. An establishment has its own registration and company foreign key. A legal name comes from the office and a CNPJ root remains eight characters.
- The migration preserves legacy full CNPJs and adds them as establishment registrations. A root maps automatically when exactly one old company matches. Additions with multiple legacy matches require an explicit company selection. An establishment's role as headquarters is left unset.
- `core.people` owns CPF and basic identity. `esocial.employment_relationships` owns employer-context matrícula and employment dates. A person can be registered independently or have several relationships, including relationships whose matrícula is unknown.
- Status is recorded by relationship, with a source, observation date, and effective date when supported by evidence. A suggestion from a spreadsheet is separate from a confirmed status. A new relationship without an explicit selection starts as undefined. Contract pay, job and hours are append-only observations. Current observations and status do not stand in for payroll-period history.
- The official eSocial worker XLSX is a registry input. Calamine parses only allowlisted fields on the server after ZIP and worksheet bounds checks. Review state is kept in session-scoped memory. Confirmation rebuilds the proposed changes inside a serialized PostgreSQL transaction. The audit retains a source hash, timing, outcome and counts. The XLSX bytes are discarded after parsing.
- The existing monthly ZIP/XML preview still performs independent, pure decimal calculations. It remains available in the browser and CLI. Persistent event ingestion or reporting can resolve through the registry after Milestone A, without changing that decimal calculation contract.

## Subsequent milestones

**B — Persistent ingestion.** Durable source intake, S-1200 reconciliation and the workflow for linking unresolved remuneration to known relationships are implemented below. Cadastral registry enrichment is implemented in Decision 009.

**C — Rubric classification.** Version mappings by employer, rubric table, code and applicable period. Preserve S-1010 and receipt-provided evidence and support manual classification. Value and hours inclusion remain independent.

**D — Reporting.** PostgreSQL repositories supply reconciled remuneration to the pure Rust calculator. Generate XLSX independently from production inputs and preserve the reference structure and formula controls. The reference overtime workbook is solely an expected-output fixture. CPF-level reference aggregation includes historical workers and distinguishes missing remuneration from the documented zero-fill presentation convention.

## Decision 003 — Durable import queue and source indexing

The persistent import page queues work in `jobs.queue`. The HTTP service streams multipart data into a private managed object and acknowledges after the source is flushed and the queue transaction commits. A server-file selection queues an opaque ID. The worker opens that entry through the read-only configured directory and publishes an immutable managed copy. Both paths retain the original source bytes and SHA-256. ZIP expansion and receipt inspection happen in the worker. Nested ZIPs spool to anonymous files rather than memory.

Each PostgreSQL worker slot holds a session advisory lock. Workers also lock a job while claiming and processing it. A dead session releases both locks, so another worker can reclaim an interrupted import. An attempt rebuilds its staging rows in bounded batches. Progress and errors are persisted, transient failures receive a bounded retry schedule, and rejected batches can be manually retried from the history. Unfinished multipart uploads are reclaimed after an hour.

The final transaction publishes event documents and successful source ordinals together. Document fingerprints deduplicate byte-identical XML globally. Variants remain available for receipt reconciliation. `esocial.finalized_event_sources` exposes provenance from completed imports. XML bodies can be retrieved by traversing the retained input in the same order.

Managed storage reserves space for accepted files and worker scratch. A cluster-wide advisory lock serializes authorizations against the aggregate reservation budget. Local staging uses one locked path per job so interruptions do not allocate new partial snapshots for the same job. Per-file expansion, directory allocations, entry count, nesting, XML tree size and the worker-to-database channel all have explicit bounds.

The unified development command `cargo leptos watch` starts the existing worker alongside the web server. Managed storage defaults to `./storage/esocial` in development and `/var/lib/platform/esocial` in production. Both defaults are restricted local paths outside fixtures and served assets. Production uses separate service users and a shared retained-file group. The worker has a private, disk-backed scratch directory. See [Phase 2.2](identity-phase22.md) for credentials, permissions and deployment requirements. Each active worker slot registers its canonical storage root with a PostgreSQL session lock. Readiness reports database, storage and processor status separately. The optional source directory is opened on demand and is independent of browser intake and readiness.

## Decision 004 — Cross-import remuneration reconciliation

Discovery reads each document's declaration and processing receipt. Employer, environment and competence come from the event. Archive membership supplies source provenance. Staging saves normalized candidates and receipt dependency keys in worker batches. Registry identity is resolved within the published views by employer registration, CPF and matrícula. A left join preserves the item whenever a registry mapping is missing, and the view reflects later registry completion.

Publication serializes the short transaction that saves the new candidates and recalculates their connected receipt and declaration components. Those components include earlier published events. The reconciler derives the effective event from accepted originals, receipt-linked retifications and exclusions. Missing references remain pending. Ambiguous receipts, event identities and incompatible chains have explicit conflict states. Source XML and superseded candidates remain available. A component above 5,000 candidates aborts the publication transaction.

Monthly, annual and prior-period items are stored separately. Original quantities, optional factors and receipt rubric natures are preserved. Exact decimal values feed the same pure Rust reducer as the stateless preview. The comparison command groups monthly items by CPF and builds a zero-filled reference detail grid. The grid convention belongs to the diagnostic report. Published items retain missing quantities.

## Decision 005 — Overtime consultation

The consultation repository reads monthly production remuneration, registries, historical company rules and provenance in a read-only repeatable-read PostgreSQL transaction. It aggregates normalized lines by worker, contract, period, table and code before passing them to the pure eSocial reporting service. Imports become visible together when publication commits. The consultation does not depend on original files, XML parsing or the import worker.

The reporting service shares decimal inclusion and percentage arithmetic with the preview calculator. Its typed results preserve coverage and missing quantities. It supplies paged worker rows and an all-workers result used by the XLSX export. Existing source provenance identifies the effective event and a completed import when available. The reference workbook remains a specification. Its profile is explicitly selected in the consultation.

The export route uses the applied query and a fresh read-only snapshot. The server-only writer maps each source detail through its resolved rule identity and checks that every worker and month reproduces the report before writing formulas and cached values. Rubric switches are editable in the workbook. The export is limited by worker count and expanded grid rows, with one concurrent export per web process.

Authenticated company access remains a deployment prerequisite. The current application protects report routes with its loopback and same-origin restriction. Worker details and provenance are resolved within the selected company and reporting interval.

## Decision 006 — Persistent intake and publication outcomes

The main import route queues one job per selected file with the existing streaming transport. The separate preview route performs a temporary calculation. The history stores the origin and publication summary, including the batch's current scope at the time its PostgreSQL publication commits. Consultation reads the latest effective projection. Employer and worker identities come from XML. Frozen counts can differ from current coverage after a subsequent import or registry update.

An explicit replay references the original retained object and links to the previous job. It preserves history and inherits the expected content digest. New decisions are derived through the same reconciler. The migration does not schedule recovery. A failed or unfinished publication never contributes to effective consultation figures.

## Decision 007 — Batch selection and unresolved relationships

A browser batch reserves the declared sizes and stages each source in managed storage. Confirmation atomically queues all staged files. A local directory selection is queued in one transaction. Existing single-file entry points and per-file reconciliation remain available. An expired draft or explicit cancellation releases unpublished objects. Files in a submitted batch publish independently, and history groups their results by batch.

CPF identifies the person. A conventional employment relationship remains unique by employer and matrícula. Nullable relationships retain independent database IDs. When an original registry workbook row lacks a matrícula, its exact workbook digest and row are linked to the confirmed relationship. This association survives reimports of the same workbook, including when a reviewer supplies the matrícula during the first review or in a later correction. A changed spreadsheet needs independent review.

Normalized remuneration retains the source declaration group. An effective declaration without matrícula remains a separate pending group until a user associates it to an existing relationship under the same company and CPF. The resolution is scoped to that source group. It neither derives a matrícula nor transfers a match to a later retification. Missing values allowed by the event layout remain distinct from malformed matrícula fields.


## Decision 008 — Shared rubric definitions and reporting profiles

Payroll-system catalogs and dated definitions live in `core`. eSocial reporting owns effective company associations and independent profile inclusions. The consultation repository resolves one catalog and profile for every requested competence and retrieves applicable definitions under the report's existing read-only snapshot. Observed employer codes and table identifiers remain unchanged. Exact table rules take precedence over generic ones within a rule level. Temporary overrides precede company exceptions, then shared profile rules. A missing switch produces an unclassified result even if the other switch is explicit.

The existing normalized remuneration and immutable event documents retain employer-context evidence. S-1010 versions and receipt rubric attributes augment event metadata. Existing normalized remuneration provides observations for previously ingested periods. Catalog confirmation is separate from ingestion, with no automatic promotion and no updates to original remuneration. XLSX and CSV previews validate named headers, bound file size and row count, and recheck conflicts within the confirmation transaction.

The pure Rust reducer produces decimal totals, averages and coverage indicators before pagination. Monthly averages use the explicitly selected calendar divisor. Both endpoints contribute remuneration. The percentage worksheet behavior uses the accumulated total. The reporting response exposes these values and the applied catalog/profile history for future exports.

Consultation includes all current statuses by default. The optional status filter uses present registry status and can remove valid historical remuneration. Admission and termination dates establish expected coverage for each known relationship. Months outside those dates do not make the averages provisional. Missing expected remuneration, unknown coverage, pending events, unclassified rubrics and missing required quantities remain visible. The chosen calendar divisor stays fixed.

For each competence with confirmed rules, the overtime report separates other eSocial payroll natures from rubrics requiring a decision. Explicit inclusions and exclusions come from the profile and any applicable overrides. An unmapped or ambiguous nature, potentially relevant item, or conflicting evidence remains available for review by rubric and competence. The underlying remuneration and receipt metadata stay available.

## Decision 009 — Cadastral registry projection

S-2200, S-2205, S-2206, S-2299 and their applicable S-3000 events are parsed into allowlisted evidence. The receipt graph reconciles them within employer, environment and cadastral event scope. Evidence and decisions keep XML fingerprints and the first import identifier. Only effective production evidence for registered employers can create employment relationships. An accepted S-2205 missing its original can supply a provisional name when no effective source supplies one. It remains pending in the review queue.

The job publishes cadastral evidence and registry changes in the existing import transaction. The same registry advisory lock coordinates manual and XLSX confirmations. CPF identifies the shared person, and employer plus matrícula identifies each conventional relationship. Source pointers distinguish fields owned by the projection from registry data and manual confirmations. Dates and current status use effective evidence. Contract observations remain historical, and superseded or excluded evidence is filtered from the current observation. An automatically created relationship that loses its admission becomes inactive for payroll matching, with its history retained.

The explicit cadastral backfill reads retained bytes through the existing queue. It has a distinct job kind so older workers cannot claim it. It skips payroll normalization and publication. Consultation and XLSX exports resolve current registry data through the same snapshot as before. The recovery does not rewrite remuneration events, normalized items or their reconciliation decisions.

## Decision 010 — Platform identity and company authorization

The Axum application resolves opaque PostgreSQL sessions before dispatching protected HTTP and Leptos requests. Authentication lives in the shared web platform. No financial or reconciliation module depends on it. Every protected resource also needs the applicable permission and company or shared-resource scope. The server uses company registration identities and employment relationships from PostgreSQL to check business scope. See [Identity rollout and permission inventory](multi-user-identity.md).

Migration 0011 introduces accounts, role templates, company assignments, credential versions, expiring revocable sessions, short-lived token challenges, throttling and an append-only audit ledger. Registry and rubric previews use the authenticated user and session. Import drafts retain those two identities in the existing batch table. Processing still uses the established PostgreSQL queue.

Do not open office access after this milestone. Lease and record-version enforcement, publication-time grant checks and the full concurrent-user acceptance tests remain rollout gates.
