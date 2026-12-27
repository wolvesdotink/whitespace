-- The role curator, which chooses the posts of the collections in Explore.
ALTER TABLE roles
    DROP CONSTRAINT roles_role_check,
    ADD CONSTRAINT roles_role_check CHECK (
        role IN ('owner', 'moderator', 'operator', 'finance', 'auditor', 'curator'));
