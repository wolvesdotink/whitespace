-- An index for the explore sample: recent posts that the hub serves,
-- scanned by published_at to read a time window without touching the
-- whole table. The partial filter matches what every public read
-- requires.
CREATE INDEX posts_by_published_at ON posts.posts (published_at DESC)
WHERE NOT deleted AND withheld_by IS NULL;
