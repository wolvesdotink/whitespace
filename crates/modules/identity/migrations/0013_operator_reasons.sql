-- Why the operator exported or deleted an account without its keys. `entry`
-- is the seq of the staff log's entry, which holds who, when, what and
-- which account. The reason stands here because no entry of that log can be
-- corrected or removed, and a reason that names a person must be.
CREATE TABLE operator_reasons (
    entry bigint PRIMARY KEY CHECK (entry >= 1),
    reason text NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 200)
);
