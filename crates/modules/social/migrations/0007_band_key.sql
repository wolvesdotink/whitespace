-- One secret key, drawn here and never changed. From it and an account comes how
-- far above a round number of followers the next band of that account begins.
-- Whoever knows it can narrow down the number of followers of an account in the
-- directory by watching its band.
CREATE TABLE band_key (
    single boolean PRIMARY KEY DEFAULT true CHECK (single),
    key uuid NOT NULL DEFAULT gen_random_uuid()
);
INSERT INTO band_key DEFAULT VALUES;
