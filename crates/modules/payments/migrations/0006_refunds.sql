-- The refunds the hub asks for: section 8 of docs/decisions/0006-money.md.
-- Times are as in 0002_transfers.sql.

-- Before when the worker leaves a payment with give_back alone.
ALTER TABLE payments
    ADD COLUMN refund_try bigint NOT NULL DEFAULT 0,
    -- Why the hub asks for no refund by itself: the provider refused one, and
    -- the money waits for staff, or staff let it go to the payee after that.
    ADD COLUMN no_refund text CHECK (no_refund IN ('refused', 'let_go'));
CREATE INDEX payments_refund ON payments (refund_try) WHERE give_back;

-- How much staff let a payee keep of what has to go back of the transfer.
ALTER TABLE transfer_intents ADD COLUMN let_go bigint NOT NULL DEFAULT 0;

-- Staff hold back every transfer to this payee.
ALTER TABLE payees ADD COLUMN suspended boolean NOT NULL DEFAULT false;

-- What staff did about a payment, and why. The staff log says so too, but
-- holds no text.
CREATE TABLE staff_actions (
    -- The client's, so a repeat does nothing.
    id uuid PRIMARY KEY,
    payment uuid NOT NULL REFERENCES payments (id),
    staff bytea NOT NULL CHECK (octet_length(staff) = 16),
    action text NOT NULL,
    reason text NOT NULL,
    at bigint NOT NULL
);
CREATE INDEX staff_actions_payment ON staff_actions (payment);
