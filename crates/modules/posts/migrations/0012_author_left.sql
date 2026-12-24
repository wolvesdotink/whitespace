-- Whether the author left the project while it was private, and did not join it
-- again before it went public. Once it is public the post shows nowhere, until
-- its author says where. Means nothing without a project. No hub that ships has
-- posts of members who left before this: only tests open projects.
ALTER TABLE posts.posts ADD COLUMN author_left boolean NOT NULL DEFAULT false;
