-- The peaks of a file of sound: how loud each two hundredth of it is, for the
-- waveform of a player (docs/decisions/0008-transcoding-service.md, "The
-- peaks"). None for a video, for a file scanned before this, for one whose peaks
-- were not found, for whatever reason, and once no live manifest names the
-- sound any more. The README of this module says more.
ALTER TABLE video_scans
    ADD COLUMN peaks bytea CHECK (octet_length(peaks) = 200);
