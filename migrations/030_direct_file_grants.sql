-- Evaluate file grants at use time. A room member's grant ceases to apply
-- when they lose the right to share that file. Grants never confer rights on
-- siblings or descendants, and a public link is a separate capability.
CREATE VIEW IF NOT EXISTS active_direct_file_grants AS
SELECT s.file_id, recipient.id AS user_id, s.permission
FROM shares AS s
JOIN files AS f ON f.id = s.file_id AND f.is_trashed = 0
JOIN users AS owner ON owner.id = f.owner_id
JOIN users AS grantor ON grantor.id = s.shared_by AND grantor.tenant_id IS owner.tenant_id
LEFT JOIN groups AS g ON g.id = s.shared_with_group
LEFT JOIN users AS group_owner ON group_owner.id = g.created_by
JOIN users AS recipient ON recipient.tenant_id IS owner.tenant_id AND (
    (s.shared_with_group IS NULL AND recipient.id = s.shared_with) OR
    (s.shared_with IS NULL AND g.id IS NOT NULL AND group_owner.tenant_id IS owner.tenant_id AND (
        recipient.id = g.created_by OR EXISTS (
            SELECT 1 FROM group_members AS gm WHERE gm.group_id = g.id AND gm.user_id = recipient.id
        )
    ))
)
WHERE s.public_token IS NULL AND s.password_hash IS NULL
  AND s.permission IN ('read', 'write', 'admin')
  AND (s.expires_at IS NULL OR julianday(s.expires_at) > julianday('now'))
  AND grantor.role <> 'disabled' AND recipient.role <> 'disabled'
  AND (owner.tenant_id IS NULL OR EXISTS (
      SELECT 1 FROM tenants WHERE id = owner.tenant_id AND is_active = 1
  ))
  AND (
      (f.room_id IS NULL AND f.owner_id = s.shared_by) OR EXISTS (
          SELECT 1 FROM room_members AS rm
          JOIN rooms AS r ON r.id = rm.room_id
          JOIN users AS room_owner ON room_owner.id = r.owner_id
          WHERE rm.room_id = f.room_id AND rm.user_id = s.shared_by
            AND room_owner.tenant_id IS owner.tenant_id
            AND (rm.role IN ('owner', 'admin') OR (rm.role = 'editor' AND s.permission <> 'admin'))
      )
  );
