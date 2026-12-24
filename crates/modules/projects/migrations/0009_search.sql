-- The words of the name, for the search. A mark of ASCII separates words, as in
-- the text of a search. Postgres writes the column with the name, so the two
-- cannot differ. A page that a moderator removed is never found, so it is not
-- in the index.
ALTER TABLE projects ADD COLUMN words tsvector NOT NULL GENERATED ALWAYS AS (
    to_tsvector('simple', translate(name, '!"#$%&''()*+,-./:;<=>?@[\]^_`{|}~', repeat(' ', 32)))
) STORED;
CREATE INDEX projects_by_words ON projects USING gin (words) WHERE removed_by = '{}';
