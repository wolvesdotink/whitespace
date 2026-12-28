-- The places that posts are about in earnest, which the worker finds once an
-- hour, see `AREA_POSTS` in src/store/areas.rs. A row says yes. It counts nothing
-- and names nobody.
CREATE TABLE posts.areas_with_posts (area text PRIMARY KEY);
