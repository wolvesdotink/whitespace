-- The devices that cannot go on in a group and ask to be added again
-- (messaging section 7.7).

ALTER TABLE messaging.members
    -- Whether the device said so and nobody added it since. A device that fell
    -- behind and is not back waits for nobody.
    ADD COLUMN waits BOOLEAN NOT NULL DEFAULT FALSE,
    -- The last day of the hub clock on which it said so: once a day counts.
    ADD COLUMN lost_day BIGINT,
    ADD CONSTRAINT members_waits CHECK (fell_behind OR NOT waits);

-- Each read of a queue looks for these, and there are few.
CREATE INDEX members_waits ON messaging.members (group_id) WHERE waits;
