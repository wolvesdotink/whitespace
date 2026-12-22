-- What the public may know of the payments, and the commission rate:
-- src/commission.rs says how both are written. This runs with search_path
-- set to costs. Amounts are minor units of the ledger currency.

-- The payments of a month that is over, written once. A total is NULL while
-- it waits because it could show what one person gave or got: the first
-- later month that can show it holds it with its own.
CREATE TABLE month_payments (
    month date PRIMARY KEY CHECK (extract(day FROM month) = 1),
    volume bigint,
    commission bigint,
    support bigint,
    borne bigint,
    CHECK ((volume IS NULL) = (commission IS NULL))
);

-- The commission rate, once a quarter, with every number that produced it.
-- The checks are the sums that a reader can repeat. Rates are basis points.
CREATE TABLE rates (
    -- The first day of the finished quarter the numbers are of.
    quarter date PRIMARY KEY CHECK (quarter = date_trunc('quarter', quarter::timestamp)),
    -- The day of the calculation. The rate applies from the next month on.
    set_on date NOT NULL,
    rate smallint NOT NULL,
    ceiling smallint NOT NULL,
    reserve_months smallint NOT NULL,
    -- The quarter's entries of the ledger, and what later entries changed in
    -- earlier quarters since the rate before.
    costs bigint NOT NULL,
    late_costs bigint NOT NULL,
    -- The sums of month_payments, a total that waits left out.
    borne bigint NOT NULL,
    commission bigint NOT NULL,
    support bigint NOT NULL,
    volume bigint NOT NULL,
    -- The reserve of the rate before; for the first rate what the months of
    -- payments before the quarter left, at least 0.
    reserve_before bigint NOT NULL,
    founders bigint NOT NULL CHECK (founders >= 0),
    reserve bigint NOT NULL CHECK (reserve >= 0),
    reserve_target bigint NOT NULL,
    -- The part of what the reserve lacks that this rate asks for, or below 0
    -- all that it holds beyond its target.
    top_up bigint NOT NULL,
    needed bigint NOT NULL,
    -- Every entry of the ledger up to the end of the quarter, as this rate
    -- saw it: what the next one finds beyond it is late.
    ledger_total bigint NOT NULL,
    CHECK (rate BETWEEN 0 AND ceiling),
    CHECK (reserve = reserve_before + commission + support + founders
                     - costs - late_costs - borne),
    CHECK (needed = costs + borne + top_up - support)
);

CREATE TRIGGER month_payments_stay BEFORE UPDATE OR DELETE ON month_payments
    FOR EACH ROW EXECUTE FUNCTION ledger_stays();
CREATE TRIGGER month_payments_stay_whole BEFORE TRUNCATE ON month_payments
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_stays();
CREATE TRIGGER rates_stay BEFORE UPDATE OR DELETE ON rates
    FOR EACH ROW EXECUTE FUNCTION ledger_stays();
CREATE TRIGGER rates_stay_whole BEFORE TRUNCATE ON rates
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_stays();
