-- Support that repeats each month: "Monthly support" in section 3 of
-- docs/decisions/0006-money.md. Times are as in 0002_transfers.sql.

-- One monthly support. Its first payment says who gives how much to whom, and
-- each later month is a payment like that one.
CREATE TABLE monthly (
    -- The first payment.
    id uuid PRIMARY KEY REFERENCES payments (id),
    -- The provider's, once the first month is paid.
    subscription_id text UNIQUE,
    -- When the newest paid month ends.
    paid_until bigint,
    -- The id that the payment of the month after gets, once the hub lets the
    -- provider charge it.
    next_payment uuid,
    -- The terms the giver agreed to for the months to come. When the hub first
    -- saw that it serves others, until the giver agrees to those.
    terms text NOT NULL REFERENCES terms_texts (version),
    terms_changed_at bigint,
    -- The commission as the giver was last told.
    commission_basis_points integer NOT NULL,
    -- When the hub first saw that the provider could not charge that month.
    failed_at bigint,
    -- Since when nothing may be charged any more, and why. A charge made
    -- later goes back.
    ended_at bigint,
    end_reason text CHECK (end_reason IN ('giver', 'cannot_receive', 'money_back', 'charge_failed', 'terms_changed', 'not_renewed')),
    -- When the worker looks at it next, or NULL once the provider ended it.
    next_try bigint,
    CHECK ((ended_at IS NULL) = (end_reason IS NULL))
);
CREATE INDEX monthly_work ON monthly (next_try) WHERE next_try IS NOT NULL;

-- Checked at the commit, so everybody locks support before monthly.
ALTER TABLE support
    ADD COLUMN monthly uuid REFERENCES monthly (id) DEFERRABLE INITIALLY DEFERRED;
CREATE INDEX support_monthly ON support (monthly) WHERE monthly IS NOT NULL;
