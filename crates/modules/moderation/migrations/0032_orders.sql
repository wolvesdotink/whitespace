-- Orders of authorities against content (articles 9 of the Digital Services
-- Act and 3 of Regulation (EU) 2021/784), as a moderator entered them from the
-- authority's mail. The hub cannot tell a forged one. No account's name or
-- words are here, and the office is named, never an official.

CREATE TABLE orders (
    order_id bytea PRIMARY KEY CHECK (octet_length(order_id) = 16),
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    kind text NOT NULL CHECK (kind IN ('terrorist', 'content')),
    authority text NOT NULL,
    country text NOT NULL CHECK (country ~ '^[A-Z]{2}$'),
    cross_border boolean NOT NULL,
    reference text NOT NULL,
    legal_basis text NOT NULL,
    received_at bigint NOT NULL,
    deadline_at bigint CHECK (deadline_at > received_at),
    category text,
    territory text NOT NULL,
    redress text NOT NULL,
    staff bytea NOT NULL CHECK (octet_length(staff) = 16),
    entered_at bigint NOT NULL,
    -- An order that is entered again once the authority cleared it up has a
    -- new time of receipt.
    UNIQUE (country, reference, received_at),
    CHECK (kind <> 'terrorist' OR deadline_at = received_at + 3600),
    CHECK ((kind = 'content') = (category IS NOT NULL))
);

-- What each order names, as the moderator entered it, and the case it opened
-- or joined: none if nobody was shown the content.
CREATE TABLE ordered (
    order_id bytea NOT NULL REFERENCES orders,
    named jsonb NOT NULL,
    case_id bytea REFERENCES cases
);

CREATE INDEX ordered_by_order ON ordered (order_id);
CREATE INDEX ordered_by_case ON ordered (case_id);
CREATE INDEX ordered_by_account ON ordered ((named ->> 'account'));

ALTER TABLE cases DROP CONSTRAINT cases_started_by_check;
ALTER TABLE cases ADD CONSTRAINT cases_started_by_check
    CHECK (started_by IN ('report', 'appeal', 'order'));
ALTER TABLE decisions DROP CONSTRAINT decisions_started_by_check;
ALTER TABLE decisions ADD CONSTRAINT decisions_started_by_check
    CHECK (started_by IN ('report', 'appeal', 'order'));

-- Why nothing was done about content that an order names, for a decision of
-- no action alone.
ALTER TABLE decisions ADD COLUMN not_followed text
    CHECK (not_followed IN ('gone', 'errors', 'unclear', 'impossible', 'owner', 'not_an_order')),
    ADD CHECK (not_followed IS NULL OR outcome = 'no_action');
