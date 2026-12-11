CREATE UNIQUE INDEX payroll_average_relationship_scope
    ON esocial.employment_relationships(company_id, id);

CREATE TABLE esocial.payroll_average_revisions (
    company_id bigint NOT NULL REFERENCES core.companies,
    relationship_id bigint NOT NULL,
    purpose text NOT NULL CHECK (purpose IN ('personalizada','conferencia_ferias')),
    reference_date date NOT NULL,
    starts_on date NOT NULL,
    ends_on date NOT NULL CHECK (ends_on >= starts_on),
    version bigint NOT NULL CHECK (version > 0),
    policy text NOT NULL CHECK (policy = 'conferencia_documental_v1'),
    author_id uuid NOT NULL REFERENCES auth.users,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    reason text NOT NULL CHECK (length(trim(reason)) BETWEEN 1 AND 1000),
    previous_state jsonb NOT NULL CHECK (jsonb_typeof(previous_state) = 'object'),
    next_state jsonb NOT NULL CHECK (jsonb_typeof(next_state) = 'object'),
    PRIMARY KEY (company_id, relationship_id, purpose, reference_date, starts_on, ends_on, policy, version),
    FOREIGN KEY (company_id, relationship_id) REFERENCES esocial.employment_relationships(company_id,id)
);

GRANT SELECT, INSERT ON esocial.payroll_average_revisions TO platform_app;
