-- Shared for readers, exclusive for role definitions changed by the database owner.
CREATE FUNCTION auth.lock_permission_definitions() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(18745,2);
    RETURN NULL;
END
$$;
CREATE TRIGGER permission_definitions_lock BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON auth.permissions
    FOR EACH STATEMENT EXECUTE FUNCTION auth.lock_permission_definitions();
CREATE TRIGGER role_permissions_lock BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON auth.role_permissions
    FOR EACH STATEMENT EXECUTE FUNCTION auth.lock_permission_definitions();
CREATE TRIGGER roles_lock BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON auth.roles
    FOR EACH STATEMENT EXECUTE FUNCTION auth.lock_permission_definitions();

-- Also serialize direct maintenance DML affecting a user's authority.
CREATE FUNCTION auth.lock_subject_change() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE subject uuid;
BEGIN
    IF TG_OP = 'UPDATE' AND NEW.user_id <> OLD.user_id THEN
        RAISE EXCEPTION 'Change authorization ownership by removing and creating separate rows';
    END IF;
    IF TG_OP = 'DELETE' THEN subject := OLD.user_id;
    ELSE subject := NEW.user_id;
    END IF;
    PERFORM pg_advisory_xact_lock(hashtextextended(subject::text, 18745));
    IF TG_OP = 'DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER company_role_subject BEFORE INSERT OR UPDATE OR DELETE ON auth.company_roles
    FOR EACH ROW EXECUTE FUNCTION auth.lock_subject_change();
CREATE TRIGGER platform_role_subject BEFORE INSERT OR UPDATE OR DELETE ON auth.global_roles
    FOR EACH ROW EXECUTE FUNCTION auth.lock_subject_change();
CREATE TRIGGER session_deadline_subject BEFORE UPDATE OF idle_until ON auth.sessions
    FOR EACH ROW WHEN (NEW.idle_until < OLD.idle_until) EXECUTE FUNCTION auth.lock_subject_change();
CREATE TRIGGER session_subject BEFORE UPDATE OF revoked_at,credential_version,absolute_until OR DELETE ON auth.sessions
    FOR EACH ROW EXECUTE FUNCTION auth.lock_subject_change();

CREATE FUNCTION auth.lock_account_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(hashtextextended(OLD.id::text, 18745));
    RETURN NEW;
END
$$;
CREATE TRIGGER account_subject BEFORE UPDATE OF disabled_at,credential_version,password_phc ON auth.users
    FOR EACH ROW EXECUTE FUNCTION auth.lock_account_change();

ALTER TABLE audit.events ADD COLUMN scope_kind text NOT NULL DEFAULT 'unknown'
    CHECK (scope_kind IN ('platform','unknown','companies'));
ALTER TABLE audit.events ADD COLUMN company_scope bigint[] NOT NULL DEFAULT '{}';
UPDATE audit.events SET scope_kind='companies', company_scope=ARRAY[company_id] WHERE company_id IS NOT NULL;
UPDATE audit.events SET scope_kind='platform' WHERE company_id IS NULL AND resource IN ('access','user','session','catalog','profile','rubric','person');
ALTER TABLE audit.events ADD CHECK ((scope_kind='companies') = (cardinality(company_scope)>0));
ALTER TABLE audit.events ADD CHECK (array_position(company_scope,NULL) IS NULL);

CREATE TABLE esocial.rubric_draft_results (
    draft_id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES auth.users,
    session_id uuid NOT NULL REFERENCES auth.sessions,
    request_digest bytea NOT NULL CHECK (octet_length(request_digest)=32),
    response jsonb NOT NULL,
    completed_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
GRANT SELECT,INSERT ON esocial.rubric_draft_results TO platform_app;

-- Only the database owner may authorize a specific immutable retained source.
CREATE TABLE jobs.legacy_publication_approvals (
    job_id bigint PRIMARY KEY REFERENCES jobs.queue,
    source_hash text NOT NULL CHECK (source_hash ~ '^[0-9a-f]{64}$'),
    approved_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
GRANT SELECT ON jobs.legacy_publication_approvals TO platform_app;

CREATE FUNCTION jobs.lock_legacy_approval(bigint,text) RETURNS bigint
    LANGUAGE sql SECURITY DEFINER SET search_path=pg_catalog AS $$
    SELECT job_id FROM jobs.legacy_publication_approvals
     WHERE job_id=$1 AND source_hash=$2 FOR SHARE
$$;
REVOKE ALL ON FUNCTION jobs.lock_legacy_approval(bigint,text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION jobs.lock_legacy_approval(bigint,text) TO platform_app;
