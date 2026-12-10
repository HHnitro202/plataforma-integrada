-- Reverse the blanket business grants introduced in 0015. Company assignments
-- and credentials remain intact. Company discovery supports access management.
DELETE FROM auth.role_permissions rp USING auth.permissions p
WHERE rp.role='administrator' AND rp.permission=p.code
  AND NOT p.global_only AND p.code <> 'companies.access';

INSERT INTO auth.role_permissions (role, permission)
VALUES ('administrator', 'users.manage'), ('administrator', 'companies.access')
ON CONFLICT DO NOTHING;
