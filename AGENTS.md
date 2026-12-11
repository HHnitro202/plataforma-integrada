# Platform workflow

The company and person registry comes first. Employment relationships and their dated observations belong to Departamento Pessoal. Company registration identifiers and establishments belong to the shared registry. Keep employer CNPJ roots distinct from full establishment CNPJs.

The official eSocial Relação de Trabalhadores XLSX is a registry input. Monthly XML and ZIP sources provide remuneration events. The reference overtime XLSX specifies report output and is never a production input. Keep the entire `fixtures/` directory ignored and local. Automated tests generate fictional XML, ZIP and XLSX inputs from test source.

Use the existing Leptos and Axum application, additive SQLx migrations, and PostgreSQL. Preserve loopback-only access until company-scoped authorization exists. The database owner runs migrations. Keep SQLx and spreadsheet parsing on the server and keep arithmetic independent of transport and persistence.

Milestone A covers registry onboarding. Persistent event reconciliation, historical employer-specific rubric classification, and workbook generation follow as separate milestones. Read docs/architecture.md for the data boundaries.

Persistent eSocial imports use jobs.queue and the existing PostgreSQL worker. Stream source uploads to restricted managed storage and queue server-file picks by opaque ID. Keep parsing out of HTTP handlers, batch staging writes, and publish only complete imports. Treat archives as transport sources. Reconcile receipts and declarations across prior imports and preserve unresolved remuneration for registry and rubric review. Use the database-owner password prompt for live migrations. Apply test migrations only to isolated disposable databases.

# Development Environment and Resource Management

## 1. Environment constraints

The development environment is a Debian 13 virtual machine with limited storage and shared infrastructure resources.

Agents must treat disk space, memory, CPU usage and background processes as finite resources.

The PostgreSQL server runs in a separate LXC. The development VM and database server must not be treated as interchangeable environments.

## 2. Git worktree management

- Create worktrees in dedicated directories alongside the main repository.
- Never create worktrees inside `target/`, `build/`, `dist/`, temporary directories or other locations intended for generated artifacts.
- Check `git worktree list` before creating another worktree.
- Reuse an appropriate existing worktree whenever possible.
- Do not create unnecessary branches or worktrees for minor changes.
- Never discard, overwrite or remove uncommitted owner changes.
- Remove obsolete worktrees only after confirming their contents are committed, preserved and approved for removal.
- Record the active branch, commit and worktree path in implementation reports.

## 3. Resource checks before implementation

Before compilation, extensive testing or other resource-intensive operations, inspect:

```bash
df -h /
df -i /
free -h
git worktree list
du -sh ~/projects/*/target 2>/dev/null
```

Account for existing compilation artifacts and the estimated requirements of the proposed operation.

Default disk-space thresholds:

- Above 25 GB available: normal development.
- Between 10 and 25 GB: review expected compilation requirements and identify unnecessary artifacts.
- Below 10 GB: stop resource-intensive operations until sufficient space is available.
- Below 5 GB: prioritize safe recovery and avoid additional compilation.

These thresholds are minimum safeguards, not guarantees that a particular build will fit.

## 4. Rust compilation management

For ordinary development and testing, prefer:

```bash
export CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_PROFILE_TEST_DEBUG=0
```

Incremental compilation or additional debug information may be enabled when specifically needed and justified.

- Reuse compatible compilation artifacts where practical.
- Avoid unnecessary full rebuilds.
- Do not repeatedly compile identical configurations without justification.
- Avoid uncontrolled parallel compilation across multiple worktrees.
- Keep native, WASM and generated frontend assets consistent with their corresponding application revision.
- Execute release builds when required by the approved validation or deployment plan.
- Do not compromise required validation merely to save resources.
- Do not change global Cargo configuration without owner approval.

## 5. Compilation artifact cleanup

Inspect generated artifact sizes after completing each implementation stage.

Identify obsolete binaries, incremental caches and intermediate compilation artifacts.

Before cleanup:

1. Verify the exact directory being removed.
2. Confirm it contains generated artifacts rather than source code or owner data.
3. Check for nested Git worktrees.
4. Ensure no active compiler, test runner or application process depends on those artifacts.
5. Preserve required deployment binaries and validation evidence.
6. Obtain approval before broad or potentially destructive cleanup.

Never execute recursive deletion or `cargo clean` against an unverified directory.

Do not delete Cargo registry caches, toolchains, database contents, private fixtures, backups or unrelated projects as routine cleanup.

## 6. Reports and validation evidence

Store permanent project documentation inside the repository under the appropriate documentation directory.

Store screenshots, test reports and other retained evidence in dedicated locations outside compilation directories.

Never use `target/` as permanent storage for:

- Git worktrees.
- Implementation reports.
- Approved plans.
- Audit findings.
- Browser screenshots required for acceptance.
- Private test datasets.
- Database backups.
- Deployment documentation.

Large evidence files should remain outside Git when appropriate, with their location documented in the corresponding report.

Never include credentials, real employee records or confidential payroll information in committed evidence.

## 7. Temporary databases and test environments

- Use explicitly identified disposable databases for automated integration testing.
- Never reset, truncate, migrate or delete the owner's active database without explicit authorization.
- Preserve UTF8 encoding and the required database roles and permissions.
- Verify the database target before executing destructive operations.
- Isolate test storage from active application storage.
- Remove temporary databases and test files created by the agent after preserving the required evidence.
- Do not leave temporary database instances, browser sessions or test servers running after validation.

## 8. Process lifecycle

Every process started by an agent must have a defined lifecycle.

- Track application servers, workers, compilation watchers and browser automation processes.
- Stop agent-created processes after completing their purpose.
- Prefer graceful shutdown.
- Do not terminate unrelated processes.
- Verify that temporary listeners and background workers have stopped.
- Avoid leaving orphaned processes consuming memory, storage or network ports.

## 9. Failure handling

If an operation fails because of insufficient disk space, memory exhaustion or another environmental limitation:

- Stop the affected operation.
- Identify the resource responsible for the failure.
- Report the actual error and observed resource usage.
- Determine whether the operation produced incomplete artifacts or partial state changes.
- Propose the smallest safe recovery procedure.
- Do not repeatedly retry the same failing operation without addressing its cause.
- Do not expand infrastructure resources without owner approval.

A resource-related failure must not be reported as a successful validation.

## 10. Mandatory resource-management report

Every implementation milestone must include:

- Active branch, commit and worktree.
- Available disk space before and after execution.
- Significant compilation artifact sizes.
- Temporary databases and directories created.
- Background processes started and stopped.
- Cleanup performed and estimated storage reclaimed.
- Remaining artifacts and their purpose.
- Resource-related failures or limitations.
- Recommended maintenance actions.

## 11. Completion criteria

An implementation stage is not complete merely because the application compiles and its tests pass.

The development environment must also remain organized, recoverable and suitable for the next implementation stage.

Preserve the owner's work, retain required evidence, remove unnecessary temporary resources safely and leave no undocumented environmental changes.

Resource management is part of software engineering quality, not an optional maintenance activity.
