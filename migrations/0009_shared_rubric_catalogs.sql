CREATE TABLE core.rubric_catalogs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 160),
    source text NOT NULL CHECK (length(btrim(source)) BETWEEN 1 AND 160),
    active boolean NOT NULL DEFAULT true,
    UNIQUE (source, name)
);

CREATE TABLE core.rubric_definitions (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    catalog_id bigint NOT NULL REFERENCES core.rubric_catalogs(id),
    code text NOT NULL CHECK (length(code) BETWEEN 1 AND 128),
    "table" text NOT NULL DEFAULT '' CHECK (length("table") <= 128),
    description text NOT NULL CHECK (length(btrim(description)) BETWEEN 1 AND 300),
    nature text CHECK (nature IS NULL OR nature ~ '^[0-9]{4}$'),
    kind text CHECK (kind IS NULL OR kind IN ('1','2','3','4')),
    "first" text NOT NULL CHECK ("first" ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
    "last" text CHECK ("last" ~ '^[0-9]{4}-(0[1-9]|1[0-2])$' AND "last" >= "first"),
    active boolean NOT NULL DEFAULT true,
    provenance text NOT NULL CHECK (length(provenance) BETWEEN 1 AND 160),
    revision integer NOT NULL DEFAULT 1 CHECK (revision > 0),
    UNIQUE (catalog_id, code, "table", "first")
);

CREATE TABLE esocial.calculation_profiles (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text UNIQUE NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 160),
    active boolean NOT NULL DEFAULT true
);

CREATE TABLE esocial.calculation_profile_rules (
    profile_id bigint NOT NULL REFERENCES esocial.calculation_profiles(id),
    definition_id bigint NOT NULL REFERENCES core.rubric_definitions(id),
    include_value boolean NOT NULL,
    count_hours boolean NOT NULL,
    PRIMARY KEY (profile_id, definition_id)
);
CREATE INDEX calculation_profile_definition ON esocial.calculation_profile_rules (definition_id);
INSERT INTO esocial.calculation_profiles(name) VALUES ('Horas extras e reflexos');

CREATE TABLE esocial.company_catalogs (
    company_id bigint NOT NULL REFERENCES core.companies(id),
    catalog_id bigint NOT NULL REFERENCES core.rubric_catalogs(id),
    profile_id bigint NOT NULL REFERENCES esocial.calculation_profiles(id),
    "first" text NOT NULL CHECK ("first" ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
    "last" text CHECK ("last" ~ '^[0-9]{4}-(0[1-9]|1[0-2])$' AND "last" >= "first"),
    PRIMARY KEY (company_id, "first")
);

ALTER TABLE esocial.overtime_reporting_rules ADD COLUMN effective_until text
    CHECK (effective_until ~ '^[0-9]{4}-(0[1-9]|1[0-2])$' AND effective_until >= effective_from);

-- Previous snapshots remain valid. Explicit source replay can fill the newly captured evidence.
GRANT UPDATE (metadata) ON esocial.imported_event_documents TO platform_app;
CREATE INDEX esocial_event_employer_metadata ON esocial.imported_event_documents
    ((metadata->>'employer_type'), (metadata->>'employer_number'))
    WHERE metadata ? 'rubric_evidence';

GRANT SELECT, INSERT ON core.rubric_catalogs, core.rubric_definitions TO platform_app;
GRANT UPDATE (description,nature,kind,"first","last",active,revision) ON core.rubric_definitions TO platform_app;
GRANT SELECT, INSERT ON esocial.calculation_profiles, esocial.calculation_profile_rules, esocial.company_catalogs TO platform_app;
GRANT UPDATE ("last") ON esocial.company_catalogs TO platform_app;
GRANT UPDATE (include_value,count_hours) ON esocial.calculation_profile_rules TO platform_app;
GRANT INSERT ON esocial.overtime_reporting_rules TO platform_app;
GRANT UPDATE (description,include_value,count_hours,effective_until) ON esocial.overtime_reporting_rules TO platform_app;
