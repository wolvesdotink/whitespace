-- What the sender attached: {"followers": 12, "posts": [{"post_id", "likes",
-- "views"}]}, as the hub counted when it stored the request. null without any,
-- once the sender took the request back, and once its account is deleted.
ALTER TABLE requests ADD COLUMN figures jsonb;
