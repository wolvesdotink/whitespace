-- What a recipient got in a year is read by the payments of which they have a
-- part or were paid the fund: section 10 of docs/decisions/0006-money.md.
CREATE INDEX IF NOT EXISTS transfer_intents_payee ON transfer_intents (payee);
