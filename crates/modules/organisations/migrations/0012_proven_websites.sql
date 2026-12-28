-- Since when, and until when, the hub knows a website as that of an
-- organisation. A replacement of a lost root key needs one at which the hub saw
-- the code of the verification for 14 days (section 20.6 of
-- docs/protocol/identity.md), so that somebody with an owner's device cannot
-- name a website of their own for it. The row stays for 30 days after the hub
-- last saw the code, so that the organisation can come back to a website that
-- somebody else made it leave. It goes at once when the website shows the code
-- of another organisation.
CREATE TABLE proven_websites (
    organisation bytea NOT NULL REFERENCES organisations (id) ON DELETE CASCADE,
    website text NOT NULL,
    proven_at timestamptz NOT NULL DEFAULT now(),
    -- The last look that found the code. The time after it counts for nothing.
    seen_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organisation, website)
);
CREATE INDEX proven_websites_website ON proven_websites (website);
INSERT INTO proven_websites (organisation, website, proven_at, seen_at)
    SELECT organisation, website, verified_at,
        CASE WHEN failed_looks = 0 THEN now() ELSE verified_at END
    FROM verified_websites;
-- When this owner last had the hub look for the code of a root key: once a
-- minute for each account.
ALTER TABLE members ADD COLUMN root_key_look_at timestamptz;
