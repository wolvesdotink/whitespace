-- kept: moderators alone still need the objects of the manifest. The hub holds
-- them for no account, so the provider serves them to nobody, and names them
-- to the provider as it names those it renews, so it deletes no bytes.
ALTER TABLE media.leases
    ADD COLUMN kept boolean NOT NULL DEFAULT false,
    ADD CHECK (NOT (kept AND renew));

-- The envelope of a manifest that went with a post its account deleted, while
-- a case needs that post. To the account and everybody else the manifest is a
-- deleted one.
ALTER TABLE media.manifests
    ADD COLUMN kept_envelope bytea,
    ADD CHECK (kept_envelope IS NULL OR envelope IS NULL);
