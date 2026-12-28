-- The organisation that paid for a story, a part of a collaboration with a
-- price: section 6 of docs/decisions/0011-collaborations.md. The publication
-- writes it, and nothing changes it. A row goes with its author's deletion of
-- the story, with their account or with that of the organisation.
--
-- The table is apart from the stories because few are paid for: neither it nor
-- its index reads the stories to begin.
CREATE TABLE stories.paid (
    story_id bytea PRIMARY KEY REFERENCES stories.stories (story_id) ON DELETE CASCADE,
    paid_by bytea NOT NULL CHECK (octet_length(paid_by) = 16)
);

CREATE INDEX paid_by_payer ON stories.paid (paid_by);
