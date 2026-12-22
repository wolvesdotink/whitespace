-- Indexes for profile search. The handle index serves prefix queries with
-- the C locale (handle ^@) and the handle_asc sort. The GIN expression
-- index serves word-prefix queries on display names with the simple
-- dictionary, which lowercases without stemming. Neither rewrites the
-- table: CREATE INDEX CONCURRENTLY would avoid blocking writes, but
-- migrations run in a transaction, and on a new table the build is fast.

CREATE INDEX profiles_handle_pattern ON profiles (handle text_pattern_ops);

CREATE INDEX profiles_display_name_tsv ON profiles
    USING gin (to_tsvector('simple', display_name));

-- The newest-first sort needs an index on (created_at DESC, account DESC)
-- so the query can walk it with a cursor.
CREATE INDEX profiles_created_at_desc ON profiles (created_at DESC, account DESC);
