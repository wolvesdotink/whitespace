-- What an account chose about pushes for new entries of its list. An account
-- without a row gets none; its devices are still told of a sign-in.
CREATE TABLE push_choices (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16),
    -- The hour of the day in UTC at which one push tells of everything new,
    -- or null for a push when something happens, at most once an hour.
    hour smallint CHECK (hour BETWEEN 0 AND 23),
    -- The highest id of the account's list when something was last added.
    newest bigint NOT NULL CHECK (newest >= 0),
    -- The highest id that a push told of or a device showed. The row does not
    -- say which of the two it was, nor when.
    told bigint NOT NULL CHECK (told >= 0),
    -- No push for news goes out before this time.
    next_at timestamptz NOT NULL
);
CREATE INDEX push_choices_due ON push_choices (next_at) WHERE newest > told;

-- When a push for news may go out next: at the next `at_hour` in UTC, or now
-- for an account without an hour.
CREATE FUNCTION next_news(at_hour smallint) RETURNS timestamptz LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN at_hour IS NULL THEN now()
        ELSE date_bin('24 hours', now(),
                 timestamptz '2000-01-01 00:00:00+00' + make_interval(hours => at_hour::integer))
             + interval '24 hours' END
$$;

-- Set while the waiting wake-up is only for news: it goes unsent after this
-- time, starts no pause, and a sign-in takes its place.
ALTER TABLE push_targets ADD COLUMN news_until timestamptz;
