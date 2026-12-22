-- The moderation case whose removal withholds the story, or null. The hub
-- serves a withheld story to nobody and keeps its row, so that a reversal
-- can lift it.
ALTER TABLE stories.stories ADD COLUMN withheld_by bytea CHECK (octet_length(withheld_by) = 16);

-- Whether the story ended and its row stays because a moderation case
-- needs it. The worker sets it when it finds the story ended, and removes
-- the row once no case needs it. Its author learns of the row only when a
-- removal withheld the story: otherwise it would tell them of a report.
ALTER TABLE stories.stories ADD COLUMN kept boolean NOT NULL DEFAULT false;
