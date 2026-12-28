-- What the fund of a project is for and what it was spent on: "A project's
-- money" in docs/PLAN.md. The payments module pays the fund to the owner and
-- shows both beside the split.

-- Empty while the owner has not said it.
ALTER TABLE projects ADD COLUMN fund_purpose text NOT NULL DEFAULT '';

-- What the owner says the fund was spent on. An entry never changes. The owner
-- can take one back: it keeps its day and its amount and loses its words.
CREATE TABLE fund_entries (
    project bytea NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    -- Drawn by the client, so a repeat makes no second entry.
    id bytea NOT NULL CHECK (octet_length(id) = 16),
    spent_on date NOT NULL,
    -- In euro cents.
    amount bigint NOT NULL CHECK (amount > 0),
    -- What for, or null once it was taken back.
    words text,
    -- The owner who wrote it, or null once their account is gone.
    written_by bytea,
    written_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project, id)
);

CREATE INDEX fund_entries_by_writer ON fund_entries (written_by, project, id);
