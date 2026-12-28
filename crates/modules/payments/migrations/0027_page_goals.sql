-- An organisation is a payee, so it can have a goal as a person has. A project
-- has none of these rows, so its goal names the project.
ALTER TABLE goals
    ALTER COLUMN payee DROP NOT NULL,
    ADD COLUMN project uuid,
    -- The account that set the goal of a project, for its export. NULL once
    -- that account is deleted, and for every other goal.
    ADD COLUMN set_by bytea,
    ADD CHECK (num_nonnulls(payee, project) = 1),
    ADD CHECK (set_by IS NULL OR project IS NOT NULL);
CREATE UNIQUE INDEX goals_open_project ON goals (project) WHERE ended_at IS NULL;
CREATE INDEX goals_set_by ON goals (set_by) WHERE set_by IS NOT NULL;

-- Whether others see the total raised of a project. No row while its owner has
-- not said so. Then they do not.
CREATE TABLE project_totals (project uuid PRIMARY KEY, shown boolean NOT NULL);
