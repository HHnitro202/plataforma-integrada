-- Retained files can be scanned for registry evidence without replaying payroll.
ALTER TABLE esocial.archive_imports
    ADD COLUMN cadastral_only boolean NOT NULL DEFAULT false,
    ADD COLUMN cadastral_summary jsonb,
    ADD CHECK (NOT cadastral_only OR retained_source_id IS NOT NULL);
ALTER TABLE esocial.archive_import_documents ADD COLUMN cadastral jsonb;

CREATE TABLE esocial.cadastral_events (
    xml_hash text PRIMARY KEY CHECK (xml_hash ~ '^[0-9a-f]{64}$'),
    first_import_id uuid NOT NULL REFERENCES esocial.archive_imports(id),
    evidence jsonb NOT NULL,
    employer_kind text GENERATED ALWAYS AS (evidence #>> '{header,authority,kind}') STORED,
    employer_number text GENERATED ALWAYS AS (evidence #>> '{header,authority,number}') STORED,
    environment text GENERATED ALWAYS AS (evidence #>> '{header,authority,environment}') STORED,
    cpf text GENERATED ALWAYS AS (evidence #>> '{header,cpf}') STORED
);
CREATE INDEX cadastral_event_employer ON esocial.cadastral_events (employer_kind,employer_number,environment);
CREATE INDEX cadastral_event_person ON esocial.cadastral_events (cpf) WHERE environment='1';

CREATE TABLE esocial.cadastral_decisions (
    xml_hash text PRIMARY KEY REFERENCES esocial.cadastral_events(xml_hash),
    state text NOT NULL CHECK (state IN ('pending','conflict','rejected','duplicate','effective','superseded','excluded','exclusion_applied')),
    reason text,
    related_hash text REFERENCES esocial.cadastral_events(xml_hash)
);

CREATE TABLE esocial.cadastral_issues (
    xml_hash text NOT NULL REFERENCES esocial.cadastral_events(xml_hash),
    code text NOT NULL,
    PRIMARY KEY (xml_hash,code)
);

-- Field-level provenance distinguishes values owned by this projection from
-- values previously entered or confirmed in the existing shared registry.
ALTER TABLE core.people
    ADD COLUMN cadastral_name_event text REFERENCES esocial.cadastral_events(xml_hash),
    ADD COLUMN cadastral_birth_event text REFERENCES esocial.cadastral_events(xml_hash);

ALTER TABLE esocial.employment_relationships
    ADD COLUMN cadastral_created boolean NOT NULL DEFAULT false,
    ADD COLUMN cadastral_inactive boolean NOT NULL DEFAULT false,
    ADD COLUMN cadastral_admission_event text REFERENCES esocial.cadastral_events(xml_hash),
    ADD COLUMN cadastral_termination_event text REFERENCES esocial.cadastral_events(xml_hash);

ALTER TABLE esocial.employment_status_history
    DROP CONSTRAINT employment_status_history_source_check,
    ADD COLUMN cadastral_event_hash text REFERENCES esocial.cadastral_events(xml_hash),
    ADD CHECK (source IN ('manual','registry','esocial')),
    ADD CHECK ((source='esocial') = (cadastral_event_hash IS NOT NULL)),
    ADD UNIQUE(relationship_id, cadastral_event_hash, status);

ALTER TABLE esocial.contract_observations
    DROP CONSTRAINT contract_observations_source_check,
    ADD COLUMN cadastral_event_hash text REFERENCES esocial.cadastral_events(xml_hash),
    ADD CHECK (source IN ('manual','registry','esocial')),
    ADD CHECK ((source='esocial') = (cadastral_event_hash IS NOT NULL));

CREATE VIEW esocial.current_employment_status AS
SELECT DISTINCT ON (h.relationship_id) h.relationship_id,h.status,h.source
FROM esocial.employment_status_history h
JOIN esocial.employment_relationships r ON r.id=h.relationship_id
LEFT JOIN esocial.cadastral_decisions d ON d.xml_hash=h.cadastral_event_hash
WHERE h.source <> 'esocial'
   OR (d.state='effective' AND NOT r.cadastral_inactive AND h.effective_on<=CURRENT_DATE
       AND ((h.status='active' AND h.effective_on=r.admission)
          OR (h.status='terminated' AND h.effective_on=r.termination)))
ORDER BY h.relationship_id,(h.source='manual') DESC,(h.source='esocial') DESC,
    CASE WHEN h.source='esocial' THEN h.effective_on END DESC NULLS LAST,
    CASE WHEN h.source='esocial' THEN (h.status='terminated') END DESC NULLS LAST,h.id DESC;

CREATE VIEW esocial.current_contract_observation AS
SELECT DISTINCT ON (o.relationship_id) o.relationship_id,o.source_hash,o.source,o.salary,o.weekly_hours,o.details
FROM esocial.contract_observations o
LEFT JOIN esocial.cadastral_decisions d ON d.xml_hash=o.cadastral_event_hash
LEFT JOIN esocial.cadastral_issues issue ON issue.xml_hash=o.cadastral_event_hash
    AND issue.code IN ('relationship_ambiguous','relationship_conflict','relationship_missing','event_outside_relationship','competing_contract_changes')
JOIN esocial.employment_relationships r ON r.id=o.relationship_id
WHERE o.source <> 'esocial'
   OR (d.state='effective' AND o.effective_on<=CURRENT_DATE AND issue.xml_hash IS NULL AND NOT r.cadastral_inactive)
ORDER BY o.relationship_id,(o.source='manual') DESC,
    coalesce(o.effective_on,o.observed_on) DESC,o.observed_on DESC,o.id DESC;

-- Change only the registry lookup on the read projection. Source events,
-- reconciled decisions and normalized payroll items are never rewritten by a backfill.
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
  AND NOT r.cadastral_inactive
LEFT JOIN esocial.remuneration_relationship_resolution rr
  ON rr.xml_hash=i.xml_hash AND rr.ordinal=i.ordinal
LEFT JOIN esocial.employment_relationships chosen
  ON chosen.id=rr.relationship_id AND chosen.company_id=e.company_id AND chosen.person_id=e.person_id
  AND NOT chosen.cadastral_inactive AND (i.matricula IS NULL OR i.matricula=chosen.matricula);

GRANT SELECT, INSERT ON esocial.cadastral_events TO platform_app;
GRANT SELECT, INSERT, UPDATE ON esocial.cadastral_decisions TO platform_app;
GRANT SELECT, INSERT, DELETE ON esocial.cadastral_issues TO platform_app;
GRANT UPDATE (cadastral_name_event,cadastral_birth_event) ON core.people TO platform_app;
GRANT UPDATE (cadastral_created,cadastral_inactive,cadastral_admission_event,cadastral_termination_event)
    ON esocial.employment_relationships TO platform_app;
GRANT SELECT ON esocial.current_employment_status,esocial.current_contract_observation TO platform_app;
