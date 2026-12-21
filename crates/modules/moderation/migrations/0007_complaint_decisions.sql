-- A moderator decides a complaint once: the case's decision stands
-- ('upheld') or is reversed ('reversed'), with the moderator's reasons for
-- the complainant, who decided, whether that was the moderator of the
-- case's decision, and when. Only the author's complaint is reversed so
-- far. The case and its decision do not change.
ALTER TABLE complaints DROP CONSTRAINT complaints_state_check;
ALTER TABLE complaints
    ADD CONSTRAINT complaints_state_check CHECK (state IN ('open', 'decided')),
    ADD COLUMN outcome text CHECK (outcome IN ('upheld', 'reversed')),
    ADD COLUMN reasons text CHECK (char_length(reasons) BETWEEN 1 AND 2000),
    ADD COLUMN staff bytea CHECK (octet_length(staff) = 16),
    ADD COLUMN same_moderator boolean,
    ADD COLUMN decided_at bigint CHECK (decided_at >= 0),
    -- The order received, for the staff list of open complaints.
    ADD COLUMN seq bigint,
    ADD CHECK (num_nulls(outcome, reasons, staff, same_moderator, decided_at)
               = CASE state WHEN 'open' THEN 5 ELSE 0 END),
    ADD CHECK (outcome IS DISTINCT FROM 'reversed' OR party = 'author');

-- Complaints received before this migration take their numbers in the
-- order received, and later ones follow them.
UPDATE complaints SET seq = ordered.n
FROM (SELECT complaint_id, row_number() OVER (ORDER BY received_at, complaint_id) AS n
      FROM complaints) AS ordered
WHERE complaints.complaint_id = ordered.complaint_id;
ALTER TABLE complaints
    ALTER COLUMN seq SET NOT NULL,
    ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY,
    ADD UNIQUE (seq);
SELECT setval(pg_get_serial_sequence('complaints', 'seq'), coalesce(max(seq), 0) + 1, false)
FROM complaints;

CREATE INDEX open_complaints ON complaints (seq) WHERE state = 'open';
