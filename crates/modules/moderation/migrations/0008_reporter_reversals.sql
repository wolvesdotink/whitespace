-- The statements lock `cases` while they build the indexes and check the
-- foreign key, which is fine at the table's size today.

-- A reversal of a reporter's complaint against a decision of no action
-- removes the post: it decides the post's open case, or a new case closed
-- at once, with a removal, and that case names the complaint. A complaint
-- makes at most one removal, and the contested case and its decision do
-- not change.
ALTER TABLE cases ADD COLUMN complaint_id bytea UNIQUE REFERENCES complaints;

-- A reporter's complaint can be reversed now. That the decision it
-- contests is one of no action is checked by the route, which reads it.
ALTER TABLE complaints DROP CONSTRAINT complaints_check1;

-- The removals that stand for a post, which a reversal looks for.
CREATE INDEX cases_by_content ON cases (kind, content_id);
