-- What a moderator told the police or another authority about a case by
-- themselves (docs/decisions/0009-orders-of-authorities.md, section 7). Staff
-- alone read it.

CREATE TABLE crime_reports (
    seq bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    case_id bytea NOT NULL REFERENCES cases,
    authority text NOT NULL,
    reference text,
    reported_at bigint NOT NULL,
    sent text NOT NULL,
    staff bytea NOT NULL CHECK (octet_length(staff) = 16),
    noted_at bigint NOT NULL
);

CREATE INDEX crime_reports_case ON crime_reports (case_id, seq);
