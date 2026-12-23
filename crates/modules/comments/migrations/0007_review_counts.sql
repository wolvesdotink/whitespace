-- How often the reviewer gave each verdict in a UTC year, for the yearly
-- transparency numbers. A verdict goes with its comment, so it is counted
-- when it is recorded. No row names a comment, a post or an account.
CREATE TABLE comments.review_counts (
    year integer NOT NULL,
    -- 'published', or 'rephrase_' or 'held_' with the reason.
    verdict text NOT NULL,
    verdicts bigint NOT NULL,
    first_day date NOT NULL DEFAULT (now() AT TIME ZONE 'UTC')::date,
    PRIMARY KEY (year, verdict)
);
-- The day the counting began.
INSERT INTO comments.review_counts (year, verdict, verdicts)
VALUES (extract(year FROM now() AT TIME ZONE 'UTC'), 'published', 0);
