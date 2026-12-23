-- The links of the page of a project, in the order its page shows them.
ALTER TABLE projects ADD COLUMN links text[] NOT NULL DEFAULT '{}';
