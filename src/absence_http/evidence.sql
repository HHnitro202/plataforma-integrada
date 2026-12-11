WITH target AS (
    SELECT r.id, r.company_id, r.matricula, p.cpf
    FROM esocial.employment_relationships r
    JOIN core.people p ON p.id=r.person_id
    WHERE r.company_id=$1 AND r.id=ANY($2) AND NOT r.cadastral_inactive
), months AS (
    SELECT * FROM unnest($3::text[], $4::date[], $5::date[]) m(competence, starts_on, ends_on)
), employer_events AS (
    SELECT e.xml_hash,e.cpf,e.competence,d.state
    FROM esocial.remuneration_events e
    JOIN esocial.remuneration_decisions d USING(xml_hash)
    JOIN core.company_identifiers c ON c.kind=e.employer_kind AND c.number=e.employer_number
    WHERE c.company_id=$1 AND e.environment='1' AND e.assessment='1' AND e.competence=ANY($3)
      AND e.kind='remuneration'
), items AS (
    SELECT e.amount, e.relationship_id, e.cpf, a.competence
    FROM esocial.effective_remuneration e
    JOIN employer_events a USING(xml_hash)
    WHERE e.period_kind='monthly' AND e.period=a.competence
), absence_documents AS (
    SELECT t.id AS relationship_id,
           coalesce(nullif(e.evidence #>> '{absence,start}', '')::date,
                    nullif(e.evidence #>> '{absence,end}', '')::date) AS first_on,
           nullif(e.evidence #>> '{absence,end}', '')::date AS last_on
    FROM esocial.cadastral_events e
    JOIN esocial.cadastral_decisions d USING(xml_hash)
    JOIN core.company_identifiers c ON c.kind=e.employer_kind AND c.number=e.employer_number
    CROSS JOIN target t
    WHERE e.evidence->>'event'='absence' AND e.environment='1' AND c.company_id=t.company_id
      AND e.cpf=t.cpf AND e.evidence->>'matricula'=t.matricula
      AND (d.state IN ('pending','conflict') OR EXISTS (
          SELECT FROM esocial.cadastral_issues issue WHERE issue.xml_hash=e.xml_hash))
)
SELECT t.id, jsonb_build_object(
    'competencia',m.competence,
    'remuneracao',CASE
        WHEN EXISTS (SELECT FROM items i WHERE i.competence=m.competence AND i.relationship_id=t.id AND i.amount<>0)
            THEN 'remuneracao_existente'
        WHEN EXISTS (SELECT FROM items i WHERE i.competence=m.competence AND i.relationship_id=t.id)
            THEN 'valor_zero_explicito'
        WHEN EXISTS (SELECT FROM employer_events e WHERE e.competence=m.competence AND e.cpf=t.cpf AND e.state IN ('pending','conflict'))
          OR EXISTS (SELECT FROM items i WHERE i.competence=m.competence AND i.cpf=t.cpf AND i.relationship_id IS NULL)
            THEN 'evidencia_insuficiente_ou_conflitante'
        WHEN EXISTS (SELECT FROM employer_events e WHERE e.competence=m.competence AND e.state='effective')
            THEN 'sem_remuneracao_publicada_do_vinculo'
        WHEN EXISTS (SELECT FROM employer_events e WHERE e.competence=m.competence)
            THEN 'evidencia_insuficiente_ou_conflitante'
        ELSE 'sem_informacao_da_competencia' END,
    'afastamentos',coalesce((
        SELECT jsonb_agg(jsonb_build_object('inicio',a.starts_on,'termino',a.ends_on,
                'documento_inicio',a.start_document,'documento_termino',a.end_document,
                'importacao_inicio',b.first_import_id,'importacao_termino',z.first_import_id,
                'origem_inicio',coalesce(b_import.reprocess_of,b.first_import_id),
                'origem_termino',coalesce(z_import.reprocess_of,z.first_import_id),
                'evento_inicio',b.evidence #>> '{header,event_id}',
                'evento_termino',z.evidence #>> '{header,event_id}',
                'evidencia',b.evidence->'absence', 'recibo_inicio',b.evidence #>> '{header,receipt}',
                'recibo_termino',z.evidence #>> '{header,receipt}') ORDER BY a.starts_on,a.start_document)
        FROM esocial.absence_periods a
        JOIN esocial.cadastral_events b ON b.xml_hash=a.start_document
        LEFT JOIN esocial.cadastral_events z ON z.xml_hash=a.end_document
        LEFT JOIN esocial.archive_imports b_import ON b_import.id=b.first_import_id
        LEFT JOIN esocial.archive_imports z_import ON z_import.id=z.first_import_id
        WHERE a.relationship_id=t.id AND a.starts_on<=m.ends_on AND (a.ends_on IS NULL OR a.ends_on>=m.starts_on)
          AND b.cpf=t.cpf AND b.evidence->>'matricula'=t.matricula
    ),'[]'::jsonb),
    'afastamento_a_revisar',EXISTS (SELECT FROM absence_documents d
        WHERE d.relationship_id=t.id AND (d.first_on IS NULL OR d.first_on<=m.ends_on)
          AND (d.last_on IS NULL OR d.last_on>=m.starts_on))
) FROM target t CROSS JOIN months m ORDER BY t.id,m.starts_on
