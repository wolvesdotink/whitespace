-- Until when an authority forbids to tell the person of its order
-- (docs/decisions/0009-orders-of-authorities.md, section 4). An order that is
-- none, `not_an_order`, silences nobody.
ALTER TABLE orders
    ADD COLUMN silent_until bigint,
    -- Whether the silence of an order against terrorist content was made longer:
    -- the law allows that once.
    ADD COLUMN silence_extended boolean NOT NULL DEFAULT false,
    -- What the authority wrote when somebody changed the day last: its reference.
    ADD COLUMN silence_reference text;

-- Whether an order forbade to tell of the removal when it was decided. Nobody
-- reads then that it was made until told_at: the author reads nothing, as of a
-- removal of a known picture, and a reporter that the case is not decided.
ALTER TABLE decisions DROP COLUMN untold;
ALTER TABLE decisions
    ADD COLUMN silent boolean NOT NULL DEFAULT false
        CHECK (NOT silent OR outcome = 'removed' AND suspended_until IS NULL AND closed IS NULL),
    ADD COLUMN untold boolean NOT NULL
        GENERATED ALWAYS AS ((matched IS TRUE OR silent) AND told_at IS NULL) STORED,
    ADD COLUMN silenced boolean NOT NULL
        GENERATED ALWAYS AS (silent AND told_at IS NULL) STORED;
CREATE INDEX decisions_untold ON decisions (decided_at) WHERE untold;
