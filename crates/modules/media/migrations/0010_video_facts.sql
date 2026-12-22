-- What an accepted scan found, for the posts and stories that name the file:
-- the duration, the size as shown, which a file of sound has not, and
-- whether it has sound. A scan accepted before has none of them, so it goes,
-- and the next report or registration starts it again.
DELETE FROM video_scans WHERE state = 'accepted';
ALTER TABLE video_scans
    ADD COLUMN duration_ms bigint,
    ADD COLUMN width       integer CHECK (width > 0),
    ADD COLUMN height      integer CHECK (height > 0),
    ADD COLUMN sound       boolean,
    ADD CHECK ((state = 'accepted') = (duration_ms IS NOT NULL AND sound IS NOT NULL)),
    ADD CHECK ((width IS NULL) = (height IS NULL));
