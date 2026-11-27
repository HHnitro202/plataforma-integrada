-- The existing UNIQUE (company_id, matricula) already permits multiple
-- independent relationships with no matrícula. A workbook row can be retried
-- using its source coordinate, even after an operator identifies its matrícula.
ALTER TABLE esocial.employment_relationships
    ADD UNIQUE (company_id, id);

CREATE TABLE esocial.employment_relationship_workbook_rows (
    company_id bigint NOT NULL,
    workbook_sha256 text NOT NULL CHECK (workbook_sha256 ~ '^[0-9a-f]{64}$'),
    workbook_row integer NOT NULL CHECK (workbook_row > 0),
    relationship_id bigint NOT NULL,
    PRIMARY KEY (company_id, workbook_sha256, workbook_row),
    FOREIGN KEY (company_id, relationship_id)
        REFERENCES esocial.employment_relationships(company_id, id)
);

GRANT SELECT, INSERT ON esocial.employment_relationship_workbook_rows TO platform_app;
