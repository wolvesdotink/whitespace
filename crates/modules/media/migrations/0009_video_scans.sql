-- The scan of a video or a file of sound: the job, then its verdict and the
-- objects it stored. src/store/video.rs says more.
CREATE TABLE video_scans (
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    media_type integer NOT NULL CHECK (media_type IN (16, 20)),
    parser     text NOT NULL CHECK (octet_length(parser) BETWEEN 1 AND 1024),
    -- accepted and refused are verdicts on the bytes and stay. A stopped scan
    -- has none, for a reason a new report can overcome.
    state      text NOT NULL CHECK (state IN ('waiting', 'accepted', 'refused', 'stopped')),
    -- Who reported the bytes and pays for the derived objects until a
    -- manifest does. A verdict names no account.
    account    bytea CHECK (octet_length(account) = 16),
    -- The problem code of a refused or stopped scan.
    code       text,
    queued_at  timestamptz NOT NULL DEFAULT now(),
    -- How often a process took the job, and when the next one may. The one
    -- that has it moves this on while it works.
    attempts   integer NOT NULL DEFAULT 0,
    free_at    timestamptz NOT NULL DEFAULT now(),
    -- The claim under which a process works on the job.
    claim      uuid,
    -- The derived objects of an accepted scan, in the order of the derivation.
    object_ids   bytea[],
    object_sizes bigint[],
    object_roles smallint[],
    PRIMARY KEY (content_id, media_type, parser),
    CHECK ((account IS NOT NULL) = (state IN ('waiting', 'stopped'))),
    CHECK ((code IS NOT NULL) = (state IN ('refused', 'stopped'))),
    CHECK ((state = 'accepted') = (object_ids IS NOT NULL)),
    CHECK (cardinality(object_ids) = cardinality(object_sizes)
        AND cardinality(object_ids) = cardinality(object_roles))
);

-- The jobs, for the claim, the clean-up and the erasure of an account.
CREATE INDEX video_scans_jobs ON video_scans (queued_at) WHERE account IS NOT NULL;
