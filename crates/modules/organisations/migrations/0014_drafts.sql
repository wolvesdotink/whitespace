-- The drafts that the members of an organisation share. The hub keeps the
-- current version of each alone.
CREATE TABLE drafts (
    organisation bytea NOT NULL REFERENCES organisations (id) ON DELETE CASCADE,
    -- Drawn by the app that made the draft.
    id bytea NOT NULL CHECK (octet_length(id) = 16),
    -- Goes up with each save.
    version integer NOT NULL CHECK (version > 0),
    text text NOT NULL,
    language text,
    paid_partnership boolean NOT NULL,
    -- The photos in their order, as `DraftPhoto` in src/drafts.rs.
    photos jsonb NOT NULL,
    -- The upload list that holds their files.
    manifest_id bytea,
    saved_by bytea,
    saved_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organisation, id),
    -- Whoever leaves takes their name along, and the draft stays.
    FOREIGN KEY (organisation, saved_by) REFERENCES members (organisation, account)
        ON DELETE SET NULL (saved_by)
);

CREATE INDEX drafts_by_manifest ON drafts (manifest_id) WHERE manifest_id IS NOT NULL;
CREATE INDEX drafts_by_save ON drafts (saved_at);
