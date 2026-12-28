-- The video or the sound of a draft, as `DraftRecording` in src/drafts.rs. Its files
-- are in the upload list of the draft.
ALTER TABLE drafts ADD COLUMN recording jsonb;
