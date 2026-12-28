-- The figures of a part that is live.

-- The hub takes them once. figures_due is when the worker looks whether the
-- terms ask for them, and null once it took them or gave up. A part that went
-- live before gets the 7 days of every other.
ALTER TABLE drafts
    ADD COLUMN figures_due bigint,
    ADD COLUMN figures_at bigint,
    ADD COLUMN likes bigint CHECK (likes >= 0),
    ADD COLUMN views bigint CHECK (views >= 0),
    ADD CONSTRAINT drafts_figures_check CHECK (
        num_nulls(figures_at, likes, views) IN (0, 3)
        AND (figures_at IS NULL OR live_at IS NOT NULL AND figures_due IS NULL)
    );

UPDATE drafts SET figures_due = live_at + 604800 WHERE live_at IS NOT NULL AND kind = 1;

CREATE INDEX drafts_by_figures_due ON drafts (figures_due) WHERE figures_due IS NOT NULL;
