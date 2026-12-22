-- Archiving: an archived project keeps its members and who could read it,
-- and takes no invitation and no change of roles. A column beside
-- is_private, so an archived project still says whether it was public.
ALTER TABLE projects ADD COLUMN archived_at timestamptz;

-- A project that is not archived has an owner. Until now one whose owner's
-- account went with no admin to follow stayed without.
UPDATE projects SET archived_at = now()
    WHERE NOT EXISTS (SELECT 1 FROM members m
                      WHERE m.project = projects.id AND m.role = 2);

-- An archived project has no open invitations: nobody could accept them.
DELETE FROM invitations i USING projects p
    WHERE p.id = i.project AND p.archived_at IS NOT NULL;
