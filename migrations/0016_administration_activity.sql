-- Legacy sessions and audit rows do not have a recorded source address.
ALTER TABLE auth.sessions ADD COLUMN last_ip inet;
GRANT UPDATE (last_ip) ON auth.sessions TO platform_app;

ALTER TABLE audit.events
    ADD COLUMN source_ip inet,
    ADD COLUMN subject_id uuid REFERENCES auth.users;
