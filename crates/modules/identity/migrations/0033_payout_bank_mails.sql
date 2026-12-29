-- A mail about another bank account for payouts names the time before which no
-- money goes there: section 7 of docs/decisions/0006-money.md. The payments
-- module owns that time, and this is the one that its event named.
ALTER TABLE mails ADD COLUMN opens_at bigint;
