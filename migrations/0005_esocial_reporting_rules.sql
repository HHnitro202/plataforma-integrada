-- Reporting rules apply from the configured competence until superseded.
-- An empty rubric table applies to any table without its own effective rule.
CREATE TABLE esocial.overtime_reporting_rules (
    company_id bigint NOT NULL REFERENCES core.companies(id),
    code text NOT NULL CHECK (length(code) BETWEEN 1 AND 128),
    rubric_table text NOT NULL DEFAULT '' CHECK (length(rubric_table) <= 128),
    effective_from text NOT NULL CHECK (effective_from ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
    description text NOT NULL CHECK (length(trim(description)) BETWEEN 1 AND 300),
    include_value boolean NOT NULL,
    count_hours boolean NOT NULL,
    PRIMARY KEY (company_id, code, rubric_table, effective_from)
);
GRANT SELECT ON esocial.overtime_reporting_rules TO platform_app;
