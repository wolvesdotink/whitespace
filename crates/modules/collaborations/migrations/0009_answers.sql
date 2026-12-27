-- What the other side said to a draft.

-- answer is 1 for a yes, 3 for changes, and NULL while the draft waits. 2 is for
-- a yes by silence, which nothing writes yet. note holds the words beside a wish
-- for changes, until the account of the side that wrote them is deleted.
ALTER TABLE drafts
    ADD COLUMN answer smallint CHECK (answer BETWEEN 1 AND 3),
    ADD COLUMN answered_at bigint,
    ADD COLUMN note text CHECK (answer = 3 OR note IS NULL),
    ADD CHECK ((answer IS NULL) = (answered_at IS NULL));
