-- A case names a profile too: its account in `author`, and in `handle`,
-- `display_name` and `bio` the words it had at the case's first report,
-- since its owner can change them at any time. `content_id` is the content
-- id of the account and these words, so a report of changed words opens a
-- case of its own. The deletion of the account clears all of them with
-- `author`: only then does a case have no `content_id`.
ALTER TABLE cases
    DROP CONSTRAINT cases_kind_check,
    ADD CONSTRAINT cases_kind_check CHECK (kind IN ('post', 'comment', 'story', 'profile')),
    ADD COLUMN handle text,
    ADD COLUMN display_name text,
    ADD COLUMN bio text,
    ALTER COLUMN content_id DROP NOT NULL,
    ADD CONSTRAINT cases_words_check CHECK (
        CASE WHEN kind = 'profile' AND author IS NOT NULL
            THEN content_id IS NOT NULL AND handle IS NOT NULL AND display_name IS NOT NULL
            ELSE (content_id IS NULL) = (kind = 'profile')
                AND handle IS NULL AND display_name IS NULL AND bio IS NULL
        END
    );
