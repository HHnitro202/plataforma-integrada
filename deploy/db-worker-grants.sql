-- Run as the schema owner after 0013. Provision platform_worker separately as
-- a login with no role memberships, superuser, database or role creation rights.
\set ON_ERROR_STOP on
BEGIN;
GRANT CONNECT ON DATABASE :DBNAME TO platform_worker;
GRANT USAGE ON SCHEMA core, esocial, jobs TO platform_worker;
GRANT SELECT ON core.companies, core.company_identifiers, core.people TO platform_worker;
GRANT INSERT, UPDATE (name,birth_date,cadastral_name_event,cadastral_birth_event) ON core.people TO platform_worker;
GRANT SELECT, INSERT ON esocial.employment_relationships, esocial.employment_status_history, esocial.contract_observations TO platform_worker;
GRANT UPDATE (admission,termination,cadastral_created,cadastral_inactive,cadastral_admission_event,cadastral_termination_event)
    ON esocial.employment_relationships TO platform_worker;
GRANT SELECT ON esocial.current_employment_status,esocial.current_contract_observation TO platform_worker;
GRANT SELECT, UPDATE ON esocial.archive_imports,esocial.import_batches TO platform_worker;
GRANT SELECT, INSERT, DELETE ON esocial.archive_import_documents TO platform_worker;
GRANT SELECT, INSERT, UPDATE (metadata) ON esocial.imported_event_documents TO platform_worker;
GRANT SELECT ON esocial.effective_remuneration_events,esocial.effective_remuneration TO platform_worker;
GRANT SELECT, INSERT ON esocial.remuneration_events,esocial.remuneration_dependencies,esocial.remuneration_items,esocial.cadastral_events TO platform_worker;
GRANT SELECT, INSERT, UPDATE ON esocial.remuneration_decisions,esocial.cadastral_decisions TO platform_worker;
GRANT SELECT, INSERT, DELETE ON esocial.cadastral_issues TO platform_worker;
GRANT SELECT, UPDATE (status,completed_at) ON jobs.queue TO platform_worker;
GRANT SELECT ON jobs.legacy_publication_approvals TO platform_worker;
GRANT EXECUTE ON FUNCTION jobs.lock_legacy_approval(bigint,text) TO platform_worker;
GRANT EXECUTE ON FUNCTION jobs.begin_legacy_publication(bigint,text) TO platform_worker;
DO $$
BEGIN
    IF to_regclass('esocial.absence_periods') IS NOT NULL THEN
        GRANT SELECT, INSERT, DELETE ON esocial.absence_periods TO platform_worker;
    END IF;
END $$;
COMMIT;
