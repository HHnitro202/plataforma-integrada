-- The existing queue remains the source of runnable jobs. Import state carries
-- workflow progress and distinguishes completed source indexing from payroll.
CREATE TABLE esocial.archive_imports (
    id uuid PRIMARY KEY,
    job_id bigint UNIQUE REFERENCES jobs.queue(id),
    source text NOT NULL CHECK (source IN ('upload', 'local')),
    local_id text CHECK (local_id ~ '^[a-f0-9]{64}$'),
    source_hash text CHECK (source_hash ~ '^[a-f0-9]{64}$'),
    source_bytes bigint CHECK (source_bytes > 0),
    reserved_bytes bigint NOT NULL CHECK (reserved_bytes >= 0),
    state text NOT NULL CHECK (state IN ('receiving','queued','running','completed','failed')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts integer NOT NULL DEFAULT 3 CHECK (max_attempts > 0),
    available_at timestamptz NOT NULL DEFAULT now(),
    created_at timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    finished_at timestamptz,
    error_code text,
    entries bigint NOT NULL DEFAULT 0,
    xml_documents bigint NOT NULL DEFAULT 0,
    nested_archives bigint NOT NULL DEFAULT 0,
    remuneration_events bigint NOT NULL DEFAULT 0,
    new_event_documents bigint NOT NULL DEFAULT 0,
    expanded_bytes bigint NOT NULL DEFAULT 0,
    db_ms bigint NOT NULL DEFAULT 0,
    worker_ms bigint NOT NULL DEFAULT 0,
    CHECK ((source='local') = (local_id IS NOT NULL))
);
CREATE INDEX archive_import_state ON esocial.archive_imports (state, available_at);
CREATE INDEX archive_import_history ON esocial.archive_imports (created_at DESC, id DESC);

-- Offsets are traversal ordinals in the retained source, including ZIP members
-- whose filenames are never exposed by the HTTP API.
CREATE TABLE esocial.archive_import_documents (
    import_id uuid NOT NULL REFERENCES esocial.archive_imports(id),
    ordinal bigint NOT NULL CHECK (ordinal > 0),
    xml_hash text NOT NULL CHECK (xml_hash ~ '^[a-f0-9]{64}$'),
    xml_bytes integer NOT NULL CHECK (xml_bytes > 0),
    metadata jsonb,
    PRIMARY KEY (import_id, ordinal)
);
CREATE INDEX archive_import_documents_hash ON esocial.archive_import_documents (xml_hash);

CREATE TABLE esocial.imported_event_documents (
    xml_hash text PRIMARY KEY CHECK (xml_hash ~ '^[a-f0-9]{64}$'),
    metadata jsonb NOT NULL
);

-- Staging rows become eligible sources only after the entire batch commits.
CREATE VIEW esocial.finalized_event_sources AS
SELECT d.xml_hash, d.import_id, d.ordinal, d.xml_bytes
FROM esocial.archive_import_documents d JOIN esocial.archive_imports i ON i.id=d.import_id
WHERE i.state='completed' AND d.metadata IS NOT NULL;

GRANT INSERT (kind) ON jobs.queue TO platform_app;
GRANT SELECT, INSERT, UPDATE ON esocial.archive_imports TO platform_app;
GRANT SELECT, INSERT, DELETE ON esocial.archive_import_documents TO platform_app;
GRANT SELECT, INSERT ON esocial.imported_event_documents TO platform_app;
GRANT SELECT ON esocial.finalized_event_sources TO platform_app;
