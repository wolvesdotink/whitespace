-- The handle of a profile that a moderation decision removed. removed_by
-- is the case id of the decision. A profile that uses such a handle is
-- withheld: no public read shows it. The handle stays taken for as long as
-- its account exists or until a moderator reverses the decision, also when
-- the profile no longer uses it, and nobody can take it, its owner
-- included.
ALTER TABLE handles ADD COLUMN removed_by bytea;
ALTER TABLE handles ADD CONSTRAINT handles_removed CHECK (
    removed_by IS NULL
    OR (octet_length(removed_by) = 16 AND account IS NOT NULL AND held_until IS NULL)
);
CREATE INDEX handles_removed_by ON handles (handle) WHERE removed_by IS NOT NULL;
