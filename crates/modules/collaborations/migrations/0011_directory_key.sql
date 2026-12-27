-- One secret key, drawn here and never changed. From it, the day and an account
-- comes the place of the account in the directory on that day. Without the
-- secret somebody could make accounts until one stands first on a day they
-- choose.
CREATE TABLE directory_key (
    single boolean PRIMARY KEY DEFAULT true CHECK (single),
    key uuid NOT NULL DEFAULT gen_random_uuid()
);
INSERT INTO directory_key DEFAULT VALUES;
