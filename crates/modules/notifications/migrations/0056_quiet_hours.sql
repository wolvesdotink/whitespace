-- The hours in which no push for news or a message wakes the devices of an
-- account, in UTC. An account without a row has none.
CREATE TABLE quiet_hours (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16),
    from_hour smallint NOT NULL CHECK (from_hour BETWEEN 0 AND 23),
    to_hour smallint NOT NULL CHECK (to_hour BETWEEN 0 AND 23),
    CHECK (from_hour <> to_hour)
);

-- When the quiet hours end that `at` lies in, or null outside them. Inside
-- them their next end comes before their next start, also across midnight.
CREATE FUNCTION quiet_end(from_hour smallint, to_hour smallint, at timestamptz)
RETURNS timestamptz LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN ends < starts THEN ends + interval '24 hours' END
    FROM (SELECT
        date_bin('24 hours', at, timestamptz '2000-01-01 00:00:00+00'
            + make_interval(hours => from_hour::integer)) AS starts,
        date_bin('24 hours', at, timestamptz '2000-01-01 00:00:00+00'
            + make_interval(hours => to_hour::integer)) AS ends) AS last
$$;
