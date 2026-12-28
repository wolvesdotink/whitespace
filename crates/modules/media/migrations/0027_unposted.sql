-- When the hub asks whether something names the manifest, by the hub clock,
-- and deletes it if nothing does. NULL once something did: whatever ends that
-- use releases the manifest. src/store/unposted.rs says more.
--
-- The manifests that are here already get their seven days from now on. The
-- default is only for them.
ALTER TABLE media.manifests ADD COLUMN ask_at bigint
    DEFAULT extract(epoch FROM now())::bigint + 604800;
ALTER TABLE media.manifests ALTER COLUMN ask_at DROP DEFAULT;
CREATE INDEX manifests_to_ask ON media.manifests (ask_at, manifest_id)
    WHERE ask_at IS NOT NULL AND envelope IS NOT NULL;
