-- The words of the names, for the search. A page that a moderator removed is
-- never found, so it is not in the index.
CREATE INDEX organisations_name_tsv ON organisations
    USING gin (to_tsvector('simple', name)) WHERE removed_by = '{}';
