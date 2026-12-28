-- When an order of an authority no longer holds, and why: somebody withdrew it,
-- or the authority of our own country found that it breaks the law
-- (docs/decisions/0009-orders-of-authorities.md, section 4).
ALTER TABLE orders
    ADD COLUMN ended text CHECK (ended IN ('withdrawn', 'violation_found')),
    ADD COLUMN ended_at bigint,
    ADD COLUMN ended_by bytea CHECK (octet_length(ended_by) = 16),
    ADD CHECK (num_nulls(ended, ended_at, ended_by) IN (0, 3)),
    ADD COLUMN holds boolean NOT NULL
        GENERATED ALWAYS AS (NOT not_an_order AND ended IS NULL) STORED;

-- What the decision of the case has to do with the order, written down since the
-- times of two clocks cannot say it: true if the order held when a moderator
-- decided, false if the case was decided before the order named its content.
-- NULL while nobody decided, and for an order that was over by then.
ALTER TABLE ordered ADD COLUMN rests boolean;

-- Of what was decided before this migration nothing says it but the two times, so
-- here alone they are compared. No order had ended by then. In the same second
-- it is taken for a removal that the order asked for, which its end takes back.
UPDATE ordered n SET rests = d.decided_at >= o.entered_at
FROM orders o, decisions d
WHERE o.order_id = n.order_id AND d.case_id = n.case_id;

-- When a removal lost the last order it rested on: it withholds nothing from then on.
ALTER TABLE decisions ADD COLUMN fell_at bigint CHECK (fell_at IS NULL OR outcome = 'removed');

-- Every decision that no longer holds, and since when: a moderator reversed it
-- on a complaint, or the order it rested on fell. Both can be, so a case can be
-- here twice.
CREATE VIEW reversals AS
    SELECT case_id, decided_at AS reversed_at FROM complaints WHERE outcome = 'reversed'
    UNION ALL
    SELECT case_id, fell_at FROM decisions WHERE fell_at IS NOT NULL;
