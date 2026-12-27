-- Silence that is a yes after a reminder.

-- due_at is when the worker looks at a waiting draft next: to send the reminder,
-- and once reminded, to take silence as a yes. A draft that waits already gets
-- its reminder a day before its answer is due, like a new one.
ALTER TABLE drafts
    ADD COLUMN reminded boolean NOT NULL DEFAULT false,
    ADD COLUMN due_at bigint;

UPDATE drafts SET due_at = answer_by - 86400;

ALTER TABLE drafts ALTER COLUMN due_at SET NOT NULL;

CREATE INDEX drafts_due ON drafts (due_at, content_id) WHERE answer IS NULL;
