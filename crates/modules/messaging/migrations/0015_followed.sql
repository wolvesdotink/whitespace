-- The end of a group that another one replaced (messaging section 8.10).
ALTER TABLE messaging.members
    -- Whether the device goes on in a replacement: it gets nothing here, and
    -- does not keep the group.
    ADD COLUMN followed BOOLEAN NOT NULL DEFAULT FALSE,
    ADD CONSTRAINT members_followed CHECK (NOT (followed AND waits));

ALTER TABLE messaging.groups
    -- The day of the hub clock on which it was started without `left_out`, for
    -- the export of that account. It goes with the account.
    ADD COLUMN left_out_day BIGINT,
    ADD CONSTRAINT groups_left_out_day CHECK (
        (left_out IS NULL) = (left_out_day IS NULL));
