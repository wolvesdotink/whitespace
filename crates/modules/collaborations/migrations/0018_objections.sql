-- What the side that paid for a part has against it, what the other side says to
-- that, and what staff decide: section 8 of docs/decisions/0011-collaborations.md.
-- The payments module knows whether the money still waits for them.
CREATE TABLE objections (
    id          bytea PRIMARY KEY CHECK (octet_length(id) = 16),
    request     bytea NOT NULL REFERENCES requests ON DELETE CASCADE,
    -- The key of the part in the payments module.
    part        bytea NOT NULL CHECK (octet_length(part) = 32),
    -- The side that objects: 1 the sender of the request, 2 who was asked.
    side        smallint NOT NULL CHECK (side IN (1, 2)),
    -- NULL once its writer is deleted.
    text        text,
    objected_at bigint NOT NULL,
    statement   text,
    stated_at   bigint,
    -- Whether the money goes back.
    returned    boolean,
    reason      text,
    staff       bytea CHECK (octet_length(staff) = 16),
    decided_at  bigint,
    UNIQUE (request, part),
    CHECK (num_nulls(returned, reason, staff, decided_at) IN (0, 4))
);
CREATE INDEX objections_undecided ON objections (objected_at, id) WHERE decided_at IS NULL;
-- 4: the side that pays objected to the draft.
ALTER TABLE drafts DROP CONSTRAINT drafts_answer_check,
    ADD CONSTRAINT drafts_answer_check CHECK (answer BETWEEN 1 AND 4);
