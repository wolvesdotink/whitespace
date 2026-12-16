-- The cursor of usage metering, see src/state/postgres/meter.rs. One row
-- at most: the provider clock reading up to which stored bytes have been
-- metered. Each metering step charges the time from this reading to its
-- own and moves the reading forward in the transaction that publishes the
-- usage, so a restart loses no stored time and counts none twice. The row
-- names no account.

CREATE TABLE metering (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    sampled_at bigint NOT NULL
);
