-- The hub looks for the code of each verified website again, about once a day.
-- The time of the next look is drawn, so that the looks spread over the day.
ALTER TABLE verified_websites
    ADD COLUMN next_look_at timestamptz NOT NULL
        DEFAULT now() + interval '1 day' * (0.75 + random() / 2),
    -- How many looks in a row found no code.
    ADD COLUMN failed_looks smallint NOT NULL DEFAULT 0;
CREATE INDEX verified_websites_next_look ON verified_websites (next_look_at);
