WITH docs AS MATERIALIZED (
    SELECT metadata,xml_hash FROM esocial.archive_import_documents WHERE import_id=$1
), own AS MATERIALIZED (
    SELECT DISTINCT ON (xml_hash) xml_hash,metadata
    FROM docs WHERE metadata IS NOT NULL ORDER BY xml_hash
), events AS MATERIALIZED (
    SELECT e.*,d.state
    FROM own JOIN esocial.remuneration_events e USING(xml_hash)
    LEFT JOIN esocial.remuneration_decisions d USING(xml_hash)
), effective AS MATERIALIZED (
    SELECT p.xml_hash,p.company_id,p.identity_state,p.period_kind
    FROM own JOIN esocial.effective_remuneration p USING(xml_hash)
), authority AS (
    SELECT DISTINCT metadata->>'employer_type' AS kind,metadata->>'employer_number' AS number
    FROM own WHERE metadata->>'employer_number' IS NOT NULL
), employers AS (
    SELECT a.kind,a.number,r.company_id,c.legal_name AS name
    FROM authority a LEFT JOIN core.company_identifiers r USING(kind,number)
    LEFT JOIN core.companies c ON c.id=r.company_id
)
SELECT jsonb_build_object(
    'employers', coalesce((SELECT jsonb_agg(to_jsonb(employers) ORDER BY kind,number) FROM employers),'[]'),
    'event_types', coalesce((SELECT jsonb_object_agg(kind,n) FROM (
        SELECT metadata->>'event_type' AS kind,count(*) AS n FROM docs WHERE metadata IS NOT NULL
        GROUP BY 1) grouped),'{}'),
    'competences', coalesce((SELECT jsonb_agg(DISTINCT competence ORDER BY competence) FROM events
        WHERE kind='remuneration' AND assessment='1' AND competence ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),'[]'),
    'workers', (SELECT count(DISTINCT cpf) FROM (
        SELECT metadata->>'worker_cpf' AS cpf FROM own UNION SELECT cpf FROM events) found),
    'duplicates', (SELECT count(*) FROM docs WHERE metadata IS NOT NULL)-$2::bigint,
    'semantic_duplicates', (SELECT count(*) FROM events WHERE state='duplicate'),
    'retifications', (SELECT count(*) FROM events WHERE header->>'retification'='2'
         AND state IN ('effective','superseded','excluded')),
    'exclusions', (SELECT count(*) FROM events WHERE state='exclusion_applied'),
    'persisted_events', (SELECT count(*) FROM events WHERE kind='remuneration'),
    'persisted_items', (SELECT count(*) FROM own JOIN esocial.remuneration_items USING(xml_hash)),
    'effective_events', (SELECT count(*) FROM events WHERE state='effective' AND kind='remuneration'),
    'effective_items', (SELECT count(*) FROM effective),
    'consultable_items', (SELECT count(*) FROM effective WHERE company_id IS NOT NULL AND period_kind='monthly'),
    'pending', (SELECT count(*) FROM (
        SELECT xml_hash FROM events WHERE state IN ('pending','conflict')
        UNION SELECT xml_hash FROM effective WHERE identity_state NOT IN ('resolved','non_production')
        UNION SELECT own.xml_hash FROM own WHERE metadata->>'employer_number' IS NULL
     ) unresolved),
    'rejected', (SELECT count(*) FROM events WHERE state='rejected'),
    'unrecognized', (SELECT count(*) FROM docs WHERE metadata IS NULL)
)
