-- Web can submit and recover jobs, and can read published data.
REVOKE INSERT, UPDATE (metadata) ON esocial.imported_event_documents FROM platform_app;
REVOKE INSERT, DELETE ON esocial.archive_import_documents FROM platform_app;
REVOKE INSERT ON esocial.remuneration_events, esocial.remuneration_dependencies, esocial.remuneration_items FROM platform_app;
REVOKE INSERT, UPDATE ON esocial.remuneration_decisions, esocial.cadastral_decisions FROM platform_app;
REVOKE INSERT ON esocial.cadastral_events FROM platform_app;
REVOKE INSERT, DELETE ON esocial.cadastral_issues FROM platform_app;
REVOKE EXECUTE ON FUNCTION jobs.lock_legacy_approval(bigint,text) FROM platform_app;
REVOKE INSERT, UPDATE ON esocial.archive_imports FROM platform_app;
GRANT INSERT (id,batch_id,file_name,source,local_id,reserved_bytes,state,source_bytes,source_hash,
    reprocess_of,retained_source_id,cadastral_only) ON esocial.archive_imports TO platform_app;
GRANT UPDATE (job_id,state,available_at,source_bytes,source_hash,reserved_bytes,finished_at,error_code,max_attempts)
    ON esocial.archive_imports TO platform_app;

-- Manual registry changes keep their established privileges. The web role
-- cannot insert worker provenance or set it during a manual correction.
REVOKE INSERT ON core.people, esocial.employment_relationships,
    esocial.employment_status_history, esocial.contract_observations FROM platform_app;
GRANT INSERT (cpf,name,birth_date,manually_confirmed) ON core.people TO platform_app;
GRANT INSERT (company_id,person_id,establishment_id,matricula,admission,termination,manually_confirmed)
    ON esocial.employment_relationships TO platform_app;
GRANT INSERT (relationship_id,status,source,observed_on,effective_on,import_id) ON esocial.employment_status_history TO platform_app;
GRANT INSERT (relationship_id,observed_on,effective_on,salary,weekly_hours,details,source_hash,source,import_id)
    ON esocial.contract_observations TO platform_app;

CREATE FUNCTION jobs.protect_web_import_state() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF current_user='platform_app' THEN
        IF NEW.state IN ('running','completed') THEN
            RAISE EXCEPTION 'Publication requires a worker' USING ERRCODE='42501';
        END IF;
        IF TG_OP='UPDATE' THEN
            IF OLD.state IN ('running','completed') THEN
                RAISE EXCEPTION 'Worker-owned import state' USING ERRCODE='42501';
            END IF;
            IF OLD.job_id IS NOT NULL AND (NEW.job_id IS DISTINCT FROM OLD.job_id
                OR NEW.source_bytes IS DISTINCT FROM OLD.source_bytes
                OR NEW.source_hash IS DISTINCT FROM OLD.source_hash) THEN
                RAISE EXCEPTION 'Retained source registration is immutable after submission' USING ERRCODE='42501';
            END IF;
        END IF;
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER protect_web_import_state BEFORE INSERT OR UPDATE ON esocial.archive_imports
    FOR EACH ROW EXECUTE FUNCTION jobs.protect_web_import_state();

CREATE FUNCTION jobs.protect_web_registry_provenance() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF current_user='platform_app' THEN
        IF TG_TABLE_NAME='people' THEN
            IF (NEW.cadastral_name_event IS NOT NULL AND NEW.cadastral_name_event IS DISTINCT FROM OLD.cadastral_name_event)
            OR (NEW.cadastral_birth_event IS NOT NULL AND NEW.cadastral_birth_event IS DISTINCT FROM OLD.cadastral_birth_event) THEN
                RAISE EXCEPTION 'Worker-owned registry provenance' USING ERRCODE='42501';
            END IF;
        ELSIF (NEW.cadastral_inactive AND NOT OLD.cadastral_inactive)
            OR NEW.cadastral_created IS DISTINCT FROM OLD.cadastral_created
            OR (NEW.cadastral_admission_event IS NOT NULL AND NEW.cadastral_admission_event IS DISTINCT FROM OLD.cadastral_admission_event)
            OR (NEW.cadastral_termination_event IS NOT NULL AND NEW.cadastral_termination_event IS DISTINCT FROM OLD.cadastral_termination_event) THEN
            RAISE EXCEPTION 'Worker-owned registry provenance' USING ERRCODE='42501';
        END IF;
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER protect_web_people_provenance BEFORE UPDATE ON core.people
    FOR EACH ROW EXECUTE FUNCTION jobs.protect_web_registry_provenance();
CREATE TRIGGER protect_web_relationship_provenance BEFORE UPDATE ON esocial.employment_relationships
    FOR EACH ROW EXECUTE FUNCTION jobs.protect_web_registry_provenance();

-- A transaction-bound publication permit is created only after locking the
-- owner's exact approval and the matching running import. It is never handed
-- to the web role, and is automatically removed in the same transaction.
CREATE TABLE jobs.publication_transactions (
    xid xid8 PRIMARY KEY,
    import_id uuid NOT NULL REFERENCES esocial.archive_imports
);
CREATE FUNCTION jobs.begin_legacy_publication(bigint,text) RETURNS boolean
    LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
DECLARE approved_import uuid;
BEGIN
    IF session_user <> 'platform_worker' THEN
        RAISE EXCEPTION 'Publication requires the worker login' USING ERRCODE='42501';
    END IF;
    PERFORM p.job_id FROM jobs.legacy_publication_approvals p
      WHERE p.job_id=$1 AND p.source_hash=$2 FOR SHARE;
    IF NOT FOUND THEN RETURN false; END IF;
    SELECT i.id INTO approved_import FROM esocial.archive_imports i
      WHERE i.job_id=$1 AND i.source_hash=$2 AND i.state='running' FOR NO KEY UPDATE;
    IF NOT FOUND THEN RETURN false; END IF;
    INSERT INTO jobs.publication_transactions VALUES(pg_current_xact_id(),approved_import);
    RETURN true;
END
$$;
REVOKE ALL ON FUNCTION jobs.begin_legacy_publication(bigint,text) FROM PUBLIC;

CREATE FUNCTION jobs.clear_publication_transaction() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
    DELETE FROM jobs.publication_transactions WHERE xid=NEW.xid;
    RETURN NULL;
END
$$;
REVOKE ALL ON FUNCTION jobs.clear_publication_transaction() FROM PUBLIC;
CREATE CONSTRAINT TRIGGER clear_publication_transaction AFTER INSERT ON jobs.publication_transactions
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION jobs.clear_publication_transaction();

CREATE FUNCTION jobs.require_legacy_publication() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
    IF session_user=current_user OR (TG_NARGS=1 AND TG_ARGV[0]='registry' AND session_user='platform_app') THEN
        RETURN NEW;
    END IF;
    IF session_user <> 'platform_worker' OR NOT EXISTS (
        SELECT FROM jobs.publication_transactions p WHERE p.xid=pg_current_xact_id_if_assigned()
          AND (TG_NARGS=0 OR TG_ARGV[0]='registry'
               OR p.import_id=(to_jsonb(NEW)->>'id')::uuid)
    ) THEN
        RAISE EXCEPTION 'Verified publication transaction required' USING ERRCODE='42501';
    END IF;
    RETURN NEW;
END
$$;
REVOKE ALL ON FUNCTION jobs.require_legacy_publication() FROM PUBLIC;

CREATE TRIGGER require_import_publication BEFORE INSERT OR UPDATE OF state ON esocial.archive_imports
    FOR EACH ROW WHEN (NEW.state='completed') EXECUTE FUNCTION jobs.require_legacy_publication('import');

DO $$
DECLARE relation text;
BEGIN
    FOREACH relation IN ARRAY ARRAY['imported_event_documents','remuneration_events','remuneration_items',
      'remuneration_dependencies','remuneration_decisions','cadastral_events','cadastral_decisions','cadastral_issues']
    LOOP
        EXECUTE format('CREATE TRIGGER require_legacy_publication BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON esocial.%I
            FOR EACH STATEMENT EXECUTE FUNCTION jobs.require_legacy_publication()',relation);
    END LOOP;
END
$$;
CREATE TRIGGER require_people_publication BEFORE INSERT OR UPDATE ON core.people
    FOR EACH STATEMENT EXECUTE FUNCTION jobs.require_legacy_publication('registry');
CREATE TRIGGER require_relationship_publication BEFORE INSERT OR UPDATE ON esocial.employment_relationships
    FOR EACH STATEMENT EXECUTE FUNCTION jobs.require_legacy_publication('registry');
CREATE TRIGGER require_status_publication BEFORE INSERT ON esocial.employment_status_history
    FOR EACH STATEMENT EXECUTE FUNCTION jobs.require_legacy_publication('registry');
CREATE TRIGGER require_contract_publication BEFORE INSERT ON esocial.contract_observations
    FOR EACH STATEMENT EXECUTE FUNCTION jobs.require_legacy_publication('registry');

REVOKE UPDATE (status,completed_at) ON jobs.queue FROM platform_app;
CREATE FUNCTION jobs.requeue_failed_archive(bigint) RETURNS void
    LANGUAGE sql SECURITY DEFINER SET search_path=pg_catalog AS $$
    UPDATE jobs.queue q SET status='queued',completed_at=NULL
    WHERE q.id=$1 AND q.kind='esocial.archive' AND q.status='done'
      AND EXISTS (SELECT FROM esocial.archive_imports i
          WHERE i.job_id=q.id AND i.state='queued' AND i.retained_source_id IS NULL)
$$;
REVOKE ALL ON FUNCTION jobs.requeue_failed_archive(bigint) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION jobs.requeue_failed_archive(bigint) TO platform_app;
