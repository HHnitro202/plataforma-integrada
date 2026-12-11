CREATE TABLE esocial.absence_periods (
    start_document text PRIMARY KEY REFERENCES esocial.cadastral_events(xml_hash),
    end_document text UNIQUE REFERENCES esocial.cadastral_events(xml_hash),
    relationship_id bigint NOT NULL REFERENCES esocial.employment_relationships(id),
    starts_on date NOT NULL,
    ends_on date,
    CHECK ((end_document IS NULL) = (ends_on IS NULL)),
    CHECK (ends_on IS NULL OR ends_on >= starts_on)
);
CREATE INDEX absence_periods_relationship ON esocial.absence_periods(relationship_id,starts_on);
CREATE TRIGGER require_legacy_publication
    BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON esocial.absence_periods
    FOR EACH STATEMENT EXECUTE FUNCTION jobs.require_legacy_publication();
GRANT SELECT ON esocial.absence_periods TO platform_app;
DO $$
BEGIN
    IF to_regrole('platform_worker') IS NOT NULL THEN
        GRANT SELECT, INSERT, DELETE ON esocial.absence_periods TO platform_worker;
    END IF;
END $$;
