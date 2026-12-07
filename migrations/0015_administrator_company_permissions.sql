-- A global Administrator assignment carries each company-scoped permission.
-- Import maintenance and owner approval remain separate roles and privileges.
INSERT INTO auth.role_permissions (role, permission)
SELECT 'administrator', code
FROM auth.permissions
WHERE NOT global_only
ON CONFLICT DO NOTHING;
