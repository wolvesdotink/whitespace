-- Complaints against a decision (article 20 of the Digital Services Act):
-- the author of a post the decision withheld, or a reporter of the case,
-- contests it. The complainant's account id goes when the account is
-- deleted; the text stays with the case, as a report's does. Nothing
-- decides a complaint yet, so 'open' is its only state.
CREATE TABLE complaints (
    complaint_id bytea PRIMARY KEY CHECK (octet_length(complaint_id) = 16),
    case_id bytea NOT NULL REFERENCES decisions,
    party text NOT NULL CHECK (party IN ('author', 'reporter')),
    complainant bytea CHECK (octet_length(complainant) = 16),
    received_at bigint NOT NULL CHECK (received_at >= 0),
    explanation text NOT NULL CHECK (char_length(explanation) BETWEEN 1 AND 2000),
    state text NOT NULL CHECK (state IN ('open')),
    -- One complaint per account, party and decision, open or later
    -- decided: a repeated complaint converges on the first. Rows without a
    -- complainant never conflict.
    UNIQUE (case_id, party, complainant)
);

-- An account's own complaints, for the export and the account deletion.
CREATE INDEX complaints_by_complainant ON complaints (complainant)
    WHERE complainant IS NOT NULL;
