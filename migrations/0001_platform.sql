-- Run as platform_owner. The runtime account is created by deploy/db-roles.sql.
CREATE SCHEMA core;
CREATE SCHEMA jobs;
CREATE SCHEMA esocial;

CREATE TABLE core.companies (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    legal_name text NOT NULL CHECK (length(trim(legal_name)) > 0),
    tax_id text NOT NULL UNIQUE CHECK (tax_id ~ '^[A-Z0-9]{12}[0-9]{2}$'),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE jobs.queue (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind text NOT NULL,
    status text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'done')),
    created_at timestamptz NOT NULL DEFAULT now(),
    completed_at timestamptz,
    CHECK ((status = 'done') = (completed_at IS NOT NULL))
);
CREATE INDEX queue_pending ON jobs.queue (kind, id) WHERE status = 'queued';

REVOKE ALL ON SCHEMA core, jobs, esocial FROM PUBLIC;
GRANT USAGE ON SCHEMA core, jobs TO platform_app;
GRANT SELECT ON core.companies, jobs.queue TO platform_app;
GRANT UPDATE (status, completed_at) ON jobs.queue TO platform_app;
-- No personal payroll data or company write permissions in this milestone.
