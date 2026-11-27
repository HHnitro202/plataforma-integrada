# Platform workflow

The company and person registry comes first. Employment relationships and their dated observations belong to Departamento Pessoal. Company registration identifiers and establishments belong to the shared registry. Keep employer CNPJ roots distinct from full establishment CNPJs.

The official eSocial Relação de Trabalhadores XLSX is a registry input. Monthly XML and ZIP sources provide remuneration events. The reference overtime XLSX specifies report output and is never a production input. Keep the entire `fixtures/` directory ignored and local. Automated tests generate fictional XML, ZIP and XLSX inputs from test source.

Use the existing Leptos and Axum application, additive SQLx migrations, and PostgreSQL. Preserve loopback-only access until company-scoped authorization exists. The database owner runs migrations. Keep SQLx and spreadsheet parsing on the server and keep arithmetic independent of transport and persistence.

Milestone A covers registry onboarding. Persistent event reconciliation, historical employer-specific rubric classification, and workbook generation follow as separate milestones. Read docs/architecture.md for the data boundaries.

Persistent eSocial imports use jobs.queue and the existing PostgreSQL worker. Stream source uploads to restricted managed storage and queue server-file picks by opaque ID. Keep parsing out of HTTP handlers, batch staging writes, and publish only complete imports. Treat archives as transport sources. Reconcile receipts and declarations across prior imports and preserve unresolved remuneration for registry and rubric review. Use the database-owner password prompt for live migrations. Apply test migrations only to isolated disposable databases.
