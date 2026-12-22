-- Indexes for profile search. The handle index serves prefix queries
-- (handle ^@) in the order newest; in the order handle the unique index
-- of handles gives the order and the prefix is a filter. The GIN expression
-- index serves word-prefix queries on display names with the simple
-- dictionary, which lowercases without stemming. CREATE INDEX takes a
-- SHARE lock: reads go on, writes wait while the three indexes build.

CREATE INDEX profiles_handle_pattern ON profiles (handle text_pattern_ops);

CREATE INDEX profiles_display_name_tsv ON profiles
    USING gin (to_tsvector('simple', display_name));

-- The newest-first sort needs an index on (created_at DESC, account DESC)
-- so the query can walk it with a cursor.
CREATE INDEX profiles_created_at_desc ON profiles (created_at DESC, account DESC);
