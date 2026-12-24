-- A case names what one side wrote in a request to work together: that side in
-- `author`, the request in `request`, and in `request_words` the words as they
-- were at the case's first report, since that side can write other terms a
-- moment later. `content_id` is the content id of all three, so a report of
-- changed words opens a case of its own. The deletion of the account clears
-- the words with `author`, as those of a profile.
-- The kind joins whatever kinds the constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE cases DROP CONSTRAINT cases_kind_check,
                 ADD CONSTRAINT cases_kind_check CHECK (%s OR kind = ''request'')',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'cases'::regclass AND conname = 'cases_kind_check');
END $$;
ALTER TABLE cases
    ADD COLUMN request bytea CHECK (octet_length(request) = 16),
    ADD COLUMN request_words jsonb,
    ADD CONSTRAINT cases_request_words_check CHECK (
        (request IS NOT NULL) = (kind = 'request')
        AND (request_words IS NOT NULL) = (kind = 'request' AND author IS NOT NULL)
    ),
    DROP CONSTRAINT cases_words_check,
    ADD CONSTRAINT cases_words_check CHECK (
        CASE WHEN kind = 'profile' AND author IS NOT NULL
            THEN content_id IS NOT NULL AND handle IS NOT NULL AND display_name IS NOT NULL
            ELSE (content_id IS NULL) = (kind IN ('profile', 'request') AND author IS NULL)
                AND handle IS NULL AND display_name IS NULL AND bio IS NULL
        END
    );
