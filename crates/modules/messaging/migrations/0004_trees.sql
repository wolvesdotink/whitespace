-- The ratchet tree of the epoch a welcome leads to, for the devices that
-- join with it. It goes with the welcome.
ALTER TABLE messaging.messages ADD COLUMN tree BYTEA;
-- Keys and signatures do not compress.
ALTER TABLE messaging.messages ALTER COLUMN tree SET STORAGE EXTERNAL;
