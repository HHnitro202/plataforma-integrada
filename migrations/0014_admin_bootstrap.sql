-- The owner can opt in to creating the initial admin after migrations.
-- No account credential is stored in migration SQL.
ALTER TABLE auth.users ADD COLUMN must_change_password boolean NOT NULL DEFAULT false;
GRANT UPDATE (must_change_password) ON auth.users TO platform_app;
