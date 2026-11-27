-- Group a selection while preserving one durable import job per source.
CREATE TABLE esocial.import_batches (
    id uuid PRIMARY KEY,
    state text NOT NULL CHECK (state IN ('draft','submitted','cancelled')),
    touched_at timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE esocial.archive_imports
    ADD COLUMN batch_id uuid REFERENCES esocial.import_batches(id),
    ADD COLUMN file_name text;
CREATE INDEX archive_import_batch ON esocial.archive_imports(batch_id);
GRANT SELECT, INSERT, UPDATE ON esocial.import_batches TO platform_app;

-- One source declaration can contain multiple unnamed relationships.
ALTER TABLE esocial.remuneration_items ADD COLUMN declaration_group integer;
CREATE TABLE esocial.remuneration_relationship_resolution (
    xml_hash text NOT NULL,
    ordinal integer NOT NULL,
    relationship_id bigint NOT NULL REFERENCES esocial.employment_relationships(id),
    resolved_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (xml_hash, ordinal),
    FOREIGN KEY (xml_hash, ordinal) REFERENCES esocial.remuneration_items(xml_hash, ordinal)
);
GRANT SELECT, INSERT ON esocial.remuneration_relationship_resolution TO platform_app;

CREATE OR REPLACE VIEW esocial.effective_remuneration AS
SELECT e.*, i.ordinal,i.period_kind,i.period,i.matricula,i.category,i.demonstrative,
       i.establishment_kind,i.establishment_number,i.lotation,i.code,i.rubric_table,
       i.quantity,i.amount,i.factor,i.natures,coalesce(r.id,chosen.id) AS relationship_id,
       CASE
         WHEN e.environment <> '1' THEN 'non_production'
         WHEN e.company_id IS NULL THEN 'company_unresolved'
         WHEN e.person_id IS NULL THEN 'person_unresolved'
         WHEN coalesce(r.id,chosen.id) IS NOT NULL THEN 'resolved'
         WHEN i.matricula IS NULL THEN 'matricula_missing'
         ELSE 'relationship_unresolved'
       END AS identity_state,
       coalesce(i.declaration_group,-i.ordinal) AS declaration_group
FROM esocial.effective_remuneration_events e
JOIN esocial.remuneration_items i USING (xml_hash)
LEFT JOIN esocial.employment_relationships r
  ON r.company_id=e.company_id AND r.person_id=e.person_id AND r.matricula=i.matricula
LEFT JOIN esocial.remuneration_relationship_resolution rr
  ON rr.xml_hash=i.xml_hash AND rr.ordinal=i.ordinal
LEFT JOIN esocial.employment_relationships chosen
  ON chosen.id=rr.relationship_id AND chosen.company_id=e.company_id AND chosen.person_id=e.person_id
  AND (i.matricula IS NULL OR i.matricula=chosen.matricula);
