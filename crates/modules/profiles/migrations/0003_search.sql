-- Indexes for profile search. The handle index serves prefix queries with
-- the C locale (LIKE 'prefix%') and the handle_asc sort. The tsvector
-- column and its GIN index serve word-prefix queries on display names
-- with the simple dictionary, which lowercases without stemming.

CREATE INDEX profiles_handle_pattern ON profiles.profiles (handle text_pattern_ops);

ALTER TABLE profiles.profiles
    ADD COLUMN display_name_tsv tsvector NOT NULL
    GENERATED ALWAYS AS (to_tsvector('simple', display_name)) STORED;

CREATE INDEX profiles_display_name_tsv ON profiles.profiles USING gin (display_name_tsv);

-- The newest-first sort needs an index on (created_at DESC, account DESC)
-- so the query can walk it with a cursor.
CREATE INDEX profiles_created_at_desc ON profiles.profiles (created_at DESC, account DESC);
