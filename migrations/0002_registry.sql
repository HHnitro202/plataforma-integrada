-- Preserve the original CNPJs while allowing companies identified by employer root only.
ALTER TABLE core.companies ALTER COLUMN tax_id DROP NOT NULL;

CREATE TABLE core.company_identifiers (
    kind text NOT NULL,
    number text NOT NULL,
    company_id bigint NOT NULL REFERENCES core.companies(id),
    PRIMARY KEY (kind, number),
    UNIQUE (company_id),
    CHECK ((kind = '1' AND number ~ '^[A-Z0-9]{8}$')
        OR (kind = '2' AND number ~ '^[0-9]{11}$'))
);

CREATE TABLE core.establishments (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    company_id bigint NOT NULL REFERENCES core.companies(id),
    kind text NOT NULL,
    number text NOT NULL,
    label text CHECK (label IS NULL OR length(trim(label)) > 0),
    UNIQUE (kind, number),
    UNIQUE (id, company_id),
    CHECK ((kind = '1' AND number ~ '^[A-Z0-9]{12}[0-9]{2}$')
        OR (kind = '3' AND number ~ '^[0-9]{14}$')
        OR (kind = '4' AND number ~ '^[0-9]{12}$'))
);

INSERT INTO core.establishments (company_id, kind, number)
SELECT id, '1', tax_id FROM core.companies WHERE tax_id IS NOT NULL;

INSERT INTO core.company_identifiers (company_id, kind, number)
SELECT min(id), '1', left(tax_id, 8) FROM core.companies WHERE tax_id IS NOT NULL
GROUP BY left(tax_id, 8) HAVING count(*) = 1;

CREATE VIEW core.legacy_employer_candidates AS
SELECT id AS company_id, left(tax_id, 8) AS number, legal_name
FROM core.companies WHERE tax_id IS NOT NULL;

CREATE TABLE core.people (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    cpf text NOT NULL UNIQUE CHECK (cpf ~ '^[0-9]{11}$'),
    name text CHECK (name IS NULL OR length(trim(name)) > 0),
    birth_date date,
    manually_confirmed boolean NOT NULL DEFAULT false
);
CREATE INDEX people_name ON core.people (lower(name));

CREATE TABLE esocial.registry_imports (
    id uuid PRIMARY KEY,
    source_type text NOT NULL CHECK (source_type IN ('upload', 'local')),
    file_hash text NOT NULL CHECK (file_hash ~ '^[a-f0-9]{64}$'),
    imported_at timestamptz NOT NULL DEFAULT now(),
    outcome text NOT NULL CHECK (outcome IN ('confirmed', 'cancelled')),
    counts jsonb NOT NULL,
    company_id bigint REFERENCES core.companies(id),
    actor_id text
);

CREATE TABLE esocial.employment_relationships (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    company_id bigint NOT NULL REFERENCES core.companies(id),
    person_id bigint NOT NULL REFERENCES core.people(id),
    establishment_id bigint,
    matricula text CHECK (matricula IS NULL OR length(trim(matricula)) BETWEEN 1 AND 30),
    admission date,
    termination date,
    manually_confirmed boolean NOT NULL DEFAULT false,
    UNIQUE (company_id, matricula),
    FOREIGN KEY (establishment_id, company_id) REFERENCES core.establishments(id, company_id),
    CHECK (admission IS NULL OR termination IS NULL OR termination >= admission)
);
CREATE INDEX relationships_person ON esocial.employment_relationships (person_id);

CREATE TABLE esocial.employment_status_history (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    relationship_id bigint NOT NULL REFERENCES esocial.employment_relationships(id),
    status text NOT NULL CHECK (status IN ('active','terminated','on_leave','suspended','undefined')),
    observed_on date NOT NULL DEFAULT CURRENT_DATE,
    effective_on date,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    import_id uuid REFERENCES esocial.registry_imports(id),
    source text NOT NULL CHECK (source IN ('manual','registry'))
);
CREATE INDEX relationship_status_latest ON esocial.employment_status_history (relationship_id, id DESC);

CREATE TABLE esocial.contract_observations (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    relationship_id bigint NOT NULL REFERENCES esocial.employment_relationships(id),
    observed_on date NOT NULL DEFAULT CURRENT_DATE,
    effective_on date,
    salary numeric CHECK (salary >= 0),
    weekly_hours numeric CHECK (weekly_hours BETWEEN 0 AND 168),
    details jsonb NOT NULL,
    source_hash text NOT NULL CHECK (source_hash ~ '^[a-f0-9]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    import_id uuid REFERENCES esocial.registry_imports(id),
    source text NOT NULL CHECK (source IN ('manual','registry')),
    UNIQUE (relationship_id, source_hash)
);

GRANT USAGE ON SCHEMA esocial TO platform_app;
GRANT SELECT ON core.legacy_employer_candidates TO platform_app;
GRANT INSERT (legal_name), UPDATE (legal_name) ON core.companies TO platform_app;
GRANT SELECT, INSERT ON core.company_identifiers TO platform_app;
GRANT SELECT, INSERT, UPDATE (label) ON core.establishments TO platform_app;
GRANT SELECT, INSERT, UPDATE (cpf, name, birth_date, manually_confirmed) ON core.people TO platform_app;
GRANT SELECT, INSERT, UPDATE (matricula, establishment_id, admission, termination, manually_confirmed)
ON esocial.employment_relationships TO platform_app;
GRANT SELECT, INSERT ON esocial.employment_status_history, esocial.contract_observations, esocial.registry_imports TO platform_app;
