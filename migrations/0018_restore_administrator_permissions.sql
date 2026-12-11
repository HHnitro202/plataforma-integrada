-- The global application administrator holds every application permission.
-- PostgreSQL grants, company assignments, and owner publication approvals are separate.
INSERT INTO auth.role_permissions (role, permission)
SELECT 'administrator', code FROM auth.permissions
ON CONFLICT DO NOTHING;
