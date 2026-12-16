-- The list of accounts the hub ended, see end_account and rule 6 in
-- src/state/postgres.rs. The provider refuses a lease of a listed account,
-- a reservation of its upload, and step 2 of an upload it makes, so a lease
-- that the hub signed before the deletion and that arrives after the
-- ending leaves no hold. A row names the account on purpose: the list is
-- the record of the ending.
--
-- seen_at is the clock reading of the first sweep that read the row; that
-- sweep reads the row before its clock, so the reading is after the row
-- was inserted. NULL until then. The sweep removes the row at the first
-- reading at or after seen_at plus 4200 seconds, when the provider
-- refuses every lease the hub signed before the deletion as expired.

CREATE TABLE ended_accounts (
    account bytea PRIMARY KEY CHECK (length(account) = 16),
    seen_at bigint
);
CREATE INDEX ended_accounts_seen ON ended_accounts (seen_at);
