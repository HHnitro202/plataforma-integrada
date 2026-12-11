-- Synthetic payroll months and E1 documentary projection for the E3 regression.
BEGIN;

INSERT INTO core.companies(legal_name)
VALUES ('Aurora Contábil Fictícia'),('Horizonte Fictícia'),('Empresa sem vínculos');

INSERT INTO core.company_identifiers(kind,number,company_id)
VALUES ('1','00000000',1),('1','00000001',2),('1','00000002',3);

INSERT INTO core.people(cpf,name)
SELECT lpad(n::text,11,'0'),
       CASE n WHEN 1 THEN 'Ana Fictícia' WHEN 2 THEN 'Bruno Fictício'
         ELSE 'Pessoa Fictícia '||lpad(n::text,2,'0') END
FROM generate_series(1,37) n ORDER BY n;

INSERT INTO esocial.employment_relationships(company_id,person_id,matricula,admission)
VALUES (1,1,'E3-A','2024-04-20'),(1,1,'E3-B','2024-04-20'),
       (2,1,'E3-A','2024-04-20'),(1,2,'E3-PEND','2024-04-20');

INSERT INTO esocial.employment_relationships(company_id,person_id,matricula,admission)
SELECT 1,id,'E3-'||id,'2024-04-20' FROM core.people WHERE id>2 ORDER BY id;

INSERT INTO core.rubric_catalogs(name,source)
VALUES ('Catálogo compartilhado fictício','Fixture E3.1');
INSERT INTO core.rubric_definitions(catalog_id,code,"table",description,nature,"first",provenance)
VALUES (1,'HX','FOLHA','Horas extras sintéticas','1003','2024-01','Fixture E3.1');
INSERT INTO esocial.calculation_profile_rules(profile_id,definition_id,include_value,count_hours)
SELECT 1,id,true,true FROM core.rubric_definitions WHERE code='HX';
INSERT INTO esocial.company_catalogs(company_id,catalog_id,profile_id,"first")
VALUES (1,1,1,'2024-01');

CREATE TEMP TABLE e3_monthly (
    digest text, cpf text, matricula text, competence text, rubric text, amount numeric, quantity numeric
) ON COMMIT DROP;

INSERT INTO e3_monthly
SELECT md5('e3-a'||m::text)||md5('fixture'||m::text),'00000000001','E3-A',to_char(m,'YYYY-MM'),'HX',
       CASE WHEN m::date='2025-08-01' THEN 0 ELSE 100 END,
       CASE WHEN m::date='2025-08-01' THEN 0 ELSE 2 END
FROM generate_series(DATE '2025-04-01',DATE '2026-04-01',INTERVAL '1 month') m;

INSERT INTO e3_monthly VALUES
    (repeat('d',64),'00000000001','E3-B','2025-05','HX',200,3),
    (repeat('e',64),'00000000001','E3-B','2025-06','HX',-20,1),
    (repeat('f',64),'00000000002','E3-PEND','2025-05','PEND',50,4);

INSERT INTO esocial.imported_event_documents(xml_hash,metadata)
SELECT digest,'{}' FROM e3_monthly;

INSERT INTO esocial.remuneration_events(xml_hash,employer_kind,employer_number,environment,competence,assessment,cpf,kind,header)
SELECT digest,'1','00000000','1',competence,'1',cpf,'remuneration','{}' FROM e3_monthly;

INSERT INTO esocial.remuneration_decisions(xml_hash,state)
SELECT digest,'effective' FROM e3_monthly;

INSERT INTO esocial.remuneration_items(xml_hash,ordinal,period_kind,period,matricula,code,rubric_table,amount,quantity,natures)
SELECT digest,1,'monthly',competence,matricula,rubric,'FOLHA',amount,quantity,'["1003"]' FROM e3_monthly;

INSERT INTO esocial.archive_imports(id,source,reserved_bytes,state)
VALUES ('00000000-0000-4000-8000-000000000030','upload',0,'completed'),
       ('00000000-0000-4000-8000-000000000031','upload',0,'completed');

INSERT INTO esocial.cadastral_events(xml_hash,first_import_id,evidence)
VALUES
    (repeat('a',64),'00000000-0000-4000-8000-000000000030',
     '{"header":{"authority":{"kind":"1","number":"00000000","environment":"1"},"cpf":"00000000001","event_id":"E3-INI","receipt":"REC-INI"},"event":"absence","matricula":"E3-A","absence":{"reason":"15","start":"2025-05-05","entitlement_start":"2024-04-20"}}'),
    (repeat('b',64),'00000000-0000-4000-8000-000000000031',
     '{"header":{"authority":{"kind":"1","number":"00000000","environment":"1"},"cpf":"00000000001","event_id":"E3-FIM","receipt":"REC-FIM"},"event":"absence","matricula":"E3-A","absence":{"end":"2025-06-03"}}');

INSERT INTO esocial.cadastral_decisions(xml_hash,state) VALUES (repeat('a',64),'effective'),(repeat('b',64),'effective');

INSERT INTO esocial.absence_periods(start_document,end_document,relationship_id,starts_on,ends_on)
VALUES (repeat('a',64),repeat('b',64),1,'2025-05-05','2025-06-03');

COMMIT;
