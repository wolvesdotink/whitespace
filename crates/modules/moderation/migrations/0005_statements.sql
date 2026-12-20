-- An author reads the statements of reasons about their own content: the
-- decisions of the cases that name them as the author.
CREATE INDEX cases_by_author ON cases (author);
