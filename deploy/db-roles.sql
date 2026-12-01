-- Run once as postgres on a fresh PostgreSQL instance with psql -f.
-- Interactive password prompts prevent passwords being embedded in the source.
\set ON_ERROR_STOP on
CREATE ROLE platform_owner LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION;
\password platform_owner
CREATE ROLE platform_app LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION;
\password platform_app
CREATE ROLE platform_worker LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
\password platform_worker
CREATE DATABASE platform OWNER platform_owner;
REVOKE ALL ON DATABASE platform FROM PUBLIC;
GRANT CONNECT ON DATABASE platform TO platform_app;
\connect platform
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
