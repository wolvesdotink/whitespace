-- When a part went live. Seven days later nobody can object any more, and its
-- money goes out: section 6 of docs/decisions/0011-collaborations.md.
ALTER TABLE parts ADD COLUMN live_at bigint;
