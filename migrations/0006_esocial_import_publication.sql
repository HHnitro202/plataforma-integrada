-- A replay opens a new queue record while keeping the original audit and object.
ALTER TABLE esocial.archive_imports
    ADD COLUMN reprocess_of uuid REFERENCES esocial.archive_imports(id),
    ADD COLUMN retained_source_id uuid REFERENCES esocial.archive_imports(id),
    ADD COLUMN publication_summary jsonb,
    ADD CHECK ((reprocess_of IS NULL) = (retained_source_id IS NULL)),
    ADD CHECK (retained_source_id IS NULL OR (source_hash IS NOT NULL AND source_bytes IS NOT NULL));
CREATE UNIQUE INDEX archive_import_one_active_replay
    ON esocial.archive_imports (retained_source_id)
    WHERE retained_source_id IS NOT NULL AND state IN ('queued','running');
