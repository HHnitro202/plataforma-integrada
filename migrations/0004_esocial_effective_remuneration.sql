-- Add normalized candidates without changing retained source files or original event rows.
ALTER TABLE esocial.archive_import_documents ADD COLUMN business jsonb;

CREATE TABLE esocial.remuneration_events (
    xml_hash text PRIMARY KEY REFERENCES esocial.imported_event_documents(xml_hash),
    employer_kind text,
    employer_number text,
    environment text,
    competence text,
    assessment text,
    cpf text,
    kind text NOT NULL CHECK (kind IN ('remuneration','exclusion')),
    header jsonb NOT NULL
);
CREATE INDEX remuneration_event_scope ON esocial.remuneration_events
    (employer_kind, employer_number, environment, assessment, competence);

-- Receipt, event-ID and declaration keys connect only related business records.
CREATE TABLE esocial.remuneration_dependencies (
    dependency text NOT NULL,
    xml_hash text NOT NULL REFERENCES esocial.remuneration_events(xml_hash),
    PRIMARY KEY (dependency, xml_hash)
);
CREATE INDEX remuneration_dependency_document ON esocial.remuneration_dependencies (xml_hash);

CREATE TABLE esocial.remuneration_items (
    xml_hash text NOT NULL REFERENCES esocial.remuneration_events(xml_hash),
    ordinal integer NOT NULL,
    period_kind text NOT NULL CHECK (period_kind IN ('monthly','annual','prior')),
    period text NOT NULL,
    matricula text,
    category text,
    demonstrative text,
    establishment_kind text,
    establishment_number text,
    lotation text,
    code text NOT NULL,
    rubric_table text NOT NULL,
    quantity numeric,
    amount numeric NOT NULL,
    factor numeric,
    natures jsonb NOT NULL,
    PRIMARY KEY (xml_hash, ordinal)
);

CREATE TABLE esocial.remuneration_decisions (
    xml_hash text PRIMARY KEY REFERENCES esocial.remuneration_events(xml_hash),
    state text NOT NULL CHECK (state IN ('effective','superseded','excluded','exclusion_applied','duplicate','pending','conflict','rejected')),
    reason text,
    related_hash text REFERENCES esocial.remuneration_events(xml_hash)
);
CREATE INDEX remuneration_decision_status ON esocial.remuneration_decisions (state);

CREATE VIEW esocial.effective_remuneration_events AS
SELECT e.xml_hash,e.employer_kind,e.employer_number,e.environment,e.competence,e.assessment,e.cpf,
       c.company_id,p.id AS person_id
FROM esocial.remuneration_events e
JOIN esocial.remuneration_decisions d ON d.xml_hash=e.xml_hash AND d.state='effective'
LEFT JOIN core.company_identifiers c ON c.kind=e.employer_kind AND c.number=e.employer_number AND e.environment='1'
LEFT JOIN core.people p ON p.cpf=e.cpf AND e.environment='1';

CREATE VIEW esocial.effective_remuneration AS
SELECT e.*, i.ordinal,i.period_kind,i.period,i.matricula,i.category,i.demonstrative,
       i.establishment_kind,i.establishment_number,i.lotation,i.code,i.rubric_table,
       i.quantity,i.amount,i.factor,i.natures,r.id AS relationship_id,
       CASE
         WHEN e.environment <> '1' THEN 'non_production'
         WHEN e.company_id IS NULL THEN 'company_unresolved'
         WHEN e.person_id IS NULL THEN 'person_unresolved'
         WHEN i.matricula IS NULL THEN 'matricula_missing'
         WHEN r.id IS NULL THEN 'relationship_unresolved'
         ELSE 'resolved'
       END AS identity_state
FROM esocial.effective_remuneration_events e
JOIN esocial.remuneration_items i USING (xml_hash)
LEFT JOIN esocial.employment_relationships r
  ON r.company_id=e.company_id AND r.person_id=e.person_id AND r.matricula=i.matricula;

-- Earlier releases retained the original sources and indexed only documents.
-- Replay them through the existing worker so the same validation applies.
UPDATE jobs.queue q SET status='queued', completed_at=NULL
FROM esocial.archive_imports i WHERE q.id=i.job_id AND i.state='completed';
UPDATE esocial.archive_imports SET state='queued',available_at=now(),
    finished_at=NULL,max_attempts=greatest(max_attempts,attempts+3)
WHERE state='completed' AND job_id IS NOT NULL;

GRANT SELECT, INSERT ON esocial.remuneration_events, esocial.remuneration_dependencies, esocial.remuneration_items TO platform_app;
GRANT SELECT, INSERT, UPDATE ON esocial.remuneration_decisions TO platform_app;
GRANT SELECT ON esocial.effective_remuneration_events, esocial.effective_remuneration TO platform_app;
