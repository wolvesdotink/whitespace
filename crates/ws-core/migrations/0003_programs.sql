-- The hub's programs and their versions. src/programs.rs writes and reads
-- them. This runs with search_path set to ws_core.
CREATE TABLE programs (
    name text NOT NULL,
    host text NOT NULL,
    -- NULL: built without deploy/release.sh, which names the version.
    version text,
    started timestamptz NOT NULL,
    last_seen timestamptz NOT NULL,
    PRIMARY KEY (name, host)
);
