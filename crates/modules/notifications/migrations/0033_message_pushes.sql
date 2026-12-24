-- The accounts that chose a push when somebody writes to them.
CREATE TABLE message_choices (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16)
);

ALTER TABLE push_targets
    -- No push for a message goes to this device before this time: an hour
    -- after the last one was marked, or at once when the device read its queue.
    ADD COLUMN message_next timestamptz NOT NULL DEFAULT '-infinity',
    -- Whether the waiting wake-up is only for a message, so that it goes when
    -- the device reads its queue. It has a `news_until` like one for news.
    ADD COLUMN for_message boolean NOT NULL DEFAULT false;
