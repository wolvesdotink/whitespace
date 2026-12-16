-- An account deletion removes the stored answers that name the account
-- (src/erase.rs). Root key statements are keyed by the account already.
-- Key standing answers are keyed by the device key, so this index finds
-- the answers of one account.
CREATE INDEX key_standings_by_account ON key_standings (account);
