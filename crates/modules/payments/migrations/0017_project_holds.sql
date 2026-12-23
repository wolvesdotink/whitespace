-- The projects whose money staff hold back: section 4 of
-- docs/decisions/0006-money.md. The reason stands in staff_actions, with the
-- payment by which staff found the project.
CREATE TABLE held_projects (project uuid PRIMARY KEY);
