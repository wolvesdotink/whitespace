-- When a draft went live.

-- live_at is the time of the publication. The post holds the words from then
-- on, so the draft forgets them. The index finds the request of a project that
-- somebody wants to leave.
ALTER TABLE drafts
    ADD COLUMN live_at bigint,
    ADD CONSTRAINT drafts_live_check CHECK (live_at IS NULL OR envelope IS NULL);

CREATE INDEX requests_by_project ON requests (project) WHERE project IS NOT NULL;
CREATE INDEX drafts_to_forget ON drafts (last_day) WHERE envelope IS NOT NULL;
