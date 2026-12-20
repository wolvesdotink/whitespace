-- Whether the hub told its hosted provider of the delisting with
-- ws_storage::delist_content. A decision puts a content id on the list,
-- untold, in its own transaction; the handler of moderation.post_removed
-- tells the provider of every untold entry and then marks it told. Rows
-- from before start untold, so the next delivery tells the provider
-- again, which changes nothing for an object it was told of.
ALTER TABLE delisted ADD COLUMN provider_told boolean NOT NULL DEFAULT false;

CREATE INDEX delisted_untold_idx ON delisted (content_id) WHERE NOT provider_told;
