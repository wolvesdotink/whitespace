-- Whether a reported message answers a story. Which one has no place here: its
-- sender chose the id, and nothing proves that there is such a story.
ALTER TABLE messages
    ADD COLUMN replies_to_story boolean NOT NULL DEFAULT false,
    ADD CHECK (NOT replies_to_story OR (replies_to IS NULL AND NOT replies_to_other));
