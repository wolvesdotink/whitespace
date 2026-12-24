-- A case names messages of a conversation too: the account that sent them in
-- `author`, and as `content_id` the content id of that account, the
-- conversation and the hub's tags on the messages, so that the same messages
-- have one open case. The hub cannot read a conversation, so the case keeps
-- what the reporter handed over, for as long as a moderator can need it.
-- The kind joins whatever kinds the constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE cases DROP CONSTRAINT cases_kind_check,
                 ADD CONSTRAINT cases_kind_check CHECK (%s OR kind = ''messages'')',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'cases'::regclass AND conname = 'cases_kind_check');
END $$;

CREATE TABLE messages (
    case_id     bytea NOT NULL REFERENCES cases,
    -- From 0, in the order in which the hub took them.
    place       smallint NOT NULL,
    message_id  bytea NOT NULL CHECK (octet_length(message_id) = 16),
    received_at bigint NOT NULL,
    -- The id of the message of the same account that it answers.
    replies_to  bytea CHECK (octet_length(replies_to) = 16),
    -- Whether it answers a message of another account, which has no id here:
    -- its sender chose it, and could choose that of a message of this case.
    replies_to_other boolean NOT NULL,
    text        text NOT NULL,
    PRIMARY KEY (case_id, place),
    CHECK (NOT replies_to_other OR replies_to IS NULL)
);
