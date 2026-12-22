-- A removal on the ground `illegal` can also suspend the content's author
-- until `suspended_until`. This is the record of what was decided. Whether
-- the suspension runs is the identity module's: a reversed complaint ends
-- it, and this stays.
ALTER TABLE decisions
    ADD COLUMN suspended_until bigint CHECK (suspended_until >= 0),
    ADD CHECK (suspended_until IS NULL OR ground = 'illegal');
