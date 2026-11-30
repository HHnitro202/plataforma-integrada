CREATE SCHEMA auth;
CREATE SCHEMA audit;
REVOKE ALL ON SCHEMA auth, audit FROM PUBLIC;

CREATE TABLE auth.users (
    id uuid PRIMARY KEY,
    login text NOT NULL UNIQUE CHECK (login ~ '^[a-z0-9][a-z0-9._@+-]{2,127}$'),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    disabled_at timestamptz,
    password_phc text CHECK (password_phc LIKE '$argon2id$%'),
    credential_version bigint NOT NULL DEFAULT 0
);

CREATE TABLE auth.roles (code text PRIMARY KEY);
CREATE TABLE auth.permissions (code text PRIMARY KEY, global_only boolean NOT NULL DEFAULT false);
CREATE TABLE auth.role_permissions (
    role text REFERENCES auth.roles ON DELETE CASCADE,
    permission text REFERENCES auth.permissions ON DELETE CASCADE,
    PRIMARY KEY (role, permission)
);
CREATE TABLE auth.global_roles (
    user_id uuid REFERENCES auth.users,
    role text REFERENCES auth.roles,
    PRIMARY KEY (user_id, role)
);
CREATE TABLE auth.company_roles (
    user_id uuid REFERENCES auth.users,
    company_id bigint REFERENCES core.companies,
    role text REFERENCES auth.roles,
    PRIMARY KEY (user_id, company_id, role)
);

INSERT INTO auth.roles VALUES ('administrator'), ('operator'), ('viewer'), ('maintenance');
INSERT INTO auth.permissions VALUES
    ('users.manage', true), ('companies.access', false),
    ('registry.read', false), ('registry.write', false),
    ('companies.create', true), ('payroll.read', false), ('payroll.export', false),
    ('imports.submit', false), ('imports.history', false), ('imports.replay', false),
    ('relationships.resolve', false), ('people.identity', true), ('rubrics.manage', true),
    ('audit.read', true), ('editing.revoke', true), ('legacy.maintenance', true);
INSERT INTO auth.role_permissions
    SELECT 'administrator', code FROM auth.permissions WHERE global_only AND code <> 'legacy.maintenance';
INSERT INTO auth.role_permissions VALUES ('maintenance', 'legacy.maintenance');
INSERT INTO auth.role_permissions
    SELECT 'operator', code FROM auth.permissions WHERE NOT global_only;
INSERT INTO auth.role_permissions VALUES
    ('viewer','companies.access'), ('viewer','registry.read'), ('viewer','payroll.read'), ('viewer','imports.history');

CREATE TABLE auth.sessions (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES auth.users,
    digest bytea NOT NULL UNIQUE CHECK (octet_length(digest)=32),
    csrf_digest bytea NOT NULL CHECK (octet_length(csrf_digest)=32),
    credential_version bigint NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    seen_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    idle_until timestamptz NOT NULL,
    absolute_until timestamptz NOT NULL,
    revoked_at timestamptz
);
CREATE INDEX active_sessions_user ON auth.sessions(user_id) WHERE revoked_at IS NULL;

CREATE TABLE auth.challenges (
    digest bytea PRIMARY KEY CHECK (octet_length(digest)=32),
    user_id uuid NOT NULL REFERENCES auth.users,
    purpose text NOT NULL CHECK (purpose IN ('enroll','reset')),
    expires_at timestamptz NOT NULL,
    consumed_at timestamptz
);
CREATE INDEX challenges_user ON auth.challenges(user_id);

CREATE TABLE auth.rate_limits (
    bucket bytea NOT NULL CHECK (octet_length(bucket)=32),
    window_start bigint NOT NULL,
    attempts integer NOT NULL,
    PRIMARY KEY (bucket, window_start)
);
CREATE INDEX rate_limits_window ON auth.rate_limits(window_start);

CREATE TABLE audit.events (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    occurred_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    actor_id uuid REFERENCES auth.users,
    actor_kind text NOT NULL CHECK (actor_kind IN ('anonymous','user','console','worker')),
    action text NOT NULL,
    resource text NOT NULL,
    target text,
    company_id bigint REFERENCES core.companies,
    outcome text NOT NULL CHECK (outcome IN ('success','failure','denied')),
    request_id uuid NOT NULL,
    job_id bigint REFERENCES jobs.queue,
    attempt integer
);
CREATE INDEX audit_events_time ON audit.events(occurred_at,id);

GRANT USAGE ON SCHEMA auth, audit TO platform_app;
GRANT SELECT ON auth.roles, auth.permissions, auth.role_permissions TO platform_app;
GRANT SELECT, INSERT ON auth.users, auth.sessions, auth.challenges TO platform_app;
GRANT UPDATE (disabled_at,password_phc,credential_version) ON auth.users TO platform_app;
GRANT UPDATE (seen_at,idle_until,revoked_at) ON auth.sessions TO platform_app;
GRANT UPDATE (consumed_at) ON auth.challenges TO platform_app;
GRANT SELECT, INSERT, DELETE ON auth.global_roles, auth.company_roles TO platform_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON auth.rate_limits TO platform_app;
GRANT INSERT, SELECT ON audit.events TO platform_app;

ALTER TABLE esocial.import_batches
    ADD COLUMN owner_user uuid REFERENCES auth.users,
    ADD COLUMN owner_session uuid REFERENCES auth.sessions,
    ADD CONSTRAINT import_batch_owner_pair CHECK ((owner_user IS NULL)=(owner_session IS NULL));

CREATE VIEW auth.published_import_companies AS
SELECT DISTINCT d.import_id,c.company_id
FROM esocial.archive_import_documents d
JOIN esocial.archive_imports i ON i.id=d.import_id AND i.state='completed'
LEFT JOIN core.company_identifiers c
    ON c.kind=d.metadata->>'employer_type' AND c.number=d.metadata->>'employer_number';
GRANT SELECT ON auth.published_import_companies TO platform_app;
