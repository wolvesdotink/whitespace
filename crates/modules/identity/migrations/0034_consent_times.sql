-- When the hub took the consent, for the notice on the account's other devices:
-- section 7 of docs/decisions/0016-sign-in.md. The day in the envelope is the
-- word of whoever held the root key. Null for one from before this column.
ALTER TABLE recovery_consents ADD COLUMN taken_at bigint;
-- The mails of the day `switched_on` that say that the way back went on or off,
-- which end at a number. Beside the consent, because it stays when the address
-- goes: an address that comes again would otherwise begin a new number.
ALTER TABLE recovery_consents ADD COLUMN switched_on bigint NOT NULL DEFAULT 0;
ALTER TABLE recovery_consents ADD COLUMN switches integer NOT NULL DEFAULT 0;
