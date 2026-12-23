-- Multiplies the posts, the comment and the story that a template account
-- published through the hub. It runs in one transaction, after `ws_load.world`
-- and `ws_load.people` hold the accounts.
--
-- The hub does not verify a row again when it reads it, so a copy keeps the
-- envelope and the record of its template and differs in the columns.

-- The accounts, and 10 posts, 50 follows and 50 likes for each.
CREATE FUNCTION pg_temp.accounts() RETURNS integer LANGUAGE sql STABLE
    RETURN (SELECT accounts FROM ws_load.world);
CREATE FUNCTION pg_temp.posts() RETURNS integer LANGUAGE sql STABLE RETURN pg_temp.accounts() * 10;

CREATE FUNCTION pg_temp.now() RETURNS bigint LANGUAGE sql STABLE
    RETURN extract(epoch FROM transaction_timestamp())::bigint;

CREATE FUNCTION pg_temp.id(kind text, n integer) RETURNS bytea LANGUAGE sql IMMUTABLE
    RETURN '\x01'::bytea || sha256(convert_to(kind || n, 'UTF8'));

-- A few accounts are popular: one in ten draws takes the first hundredth.
-- `Person::somebody` draws the same way.
CREATE FUNCTION pg_temp.somebody() RETURNS integer LANGUAGE sql VOLATILE
    RETURN floor(pg_temp.accounts() * power(random(), 2))::integer;

-- In a thin fill: zeros, which Postgres compresses, in place of a signature.
CREATE FUNCTION pg_temp.thin(bytes bytea) RETURNS bytea LANGUAGE sql STABLE
    RETURN CASE WHEN (SELECT thin FROM ws_load.world)
        THEN substring(bytes, 1, length(bytes) - 3309) || decode(repeat('00', 3309), 'hex')
        ELSE bytes END;

INSERT INTO profiles.accounts (account) SELECT account FROM ws_load.people;
INSERT INTO profiles.handles (handle, account) SELECT 'p' || n || '.p', account FROM ws_load.people;
INSERT INTO profiles.profiles (account, handle, display_name, bio, created_at, updated_at)
    SELECT account, 'p' || n || '.p', 'Person ' || n, 'I walk, and I write about it.', at, at
    FROM ws_load.people, LATERAL (SELECT pg_temp.now() - (random() * 8640000)::integer AS at);

CREATE TEMP TABLE follows AS
    SELECT DISTINCT floor(random() * pg_temp.accounts())::integer AS a, pg_temp.somebody() AS b
    FROM generate_series(1, pg_temp.accounts() * 50);
DELETE FROM follows WHERE a = b;
ANALYZE ws_load.people, follows;
INSERT INTO social.accounts
        (account, following_count, following_issued, follower_count, follower_issued)
    SELECT account, coalesce(a.all, 0), coalesce(a.all, 0), coalesce(b.all, 0), coalesce(b.all, 0)
    FROM ws_load.people
    LEFT JOIN (SELECT a AS n, count(*) AS all FROM follows GROUP BY a) a USING (n)
    LEFT JOIN (SELECT b AS n, count(*) AS all FROM follows GROUP BY b) b USING (n);
INSERT INTO social.follows (follower, followee, following_position, follower_position, kind)
    SELECT a.account, b.account, row_number() OVER (PARTITION BY f.a ORDER BY f.b),
        row_number() OVER (PARTITION BY f.b ORDER BY f.a), 0
    FROM follows f JOIN ws_load.people a ON a.n = f.a JOIN ws_load.people b ON b.n = f.b;
INSERT INTO notifications.notifications (account, seq, kind, subject, made_at)
    SELECT followee, follower_position, 'followed', follower, pg_temp.now()
    FROM social.follows WHERE follower_position <= 20;
INSERT INTO notifications.last_ids (account, seq)
    SELECT account, max(seq) FROM notifications.notifications GROUP BY account;

-- The posts of 100 days, at an even pace, below the ones of the template.
CREATE TEMP TABLE templates AS
    SELECT row_number() OVER (ORDER BY seq)::integer AS template, * FROM posts.posts;
UPDATE posts.posts SET seq = seq + pg_temp.posts();
UPDATE posts.publication_counter SET value = value + pg_temp.posts();
-- The template published three texts, eight photos and a video. Of a hundred
-- posts one has a video and a third a photo.
CREATE TEMP TABLE posts AS
    SELECT p.n, account, key_id, at,
        CASE WHEN p.n % 100 = 0 THEN 12 WHEN p.n % 3 = 0 THEN 4 + p.n / 3 % 8 ELSE 1 + p.n % 3 END
            AS template
    FROM (SELECT n, pg_temp.somebody() AS who,
              pg_temp.now() - 8640000 + (8640000.0 * n / pg_temp.posts())::bigint AS at
          FROM generate_series(1, pg_temp.posts()) n) p
    JOIN ws_load.people a ON a.n = p.who;
ANALYZE posts, templates;
INSERT INTO media.manifests (manifest_id, account, signer_key_id, received_at, envelope)
    SELECT pg_temp.id('manifest', n), p.account, key_id, at, pg_temp.thin(m.envelope)
    FROM posts p JOIN templates t USING (template) JOIN media.manifests m USING (manifest_id);
-- Leases that nobody renews, so the worker leaves them alone.
INSERT INTO media.leases
        (manifest_id, provider_id, issued_at, retain_until, renew, envelope, next_attempt_at)
    SELECT pg_temp.id('manifest', n), provider_id, issued_at, retain_until, false,
        pg_temp.thin(l.envelope), next_attempt_at
    FROM posts p JOIN templates t USING (template) JOIN media.leases l USING (manifest_id);
INSERT INTO media.manifest_objects
        (manifest_id, position, content_id, size, media_type, role, source, derivation)
    SELECT pg_temp.id('manifest', n), position, content_id, size, media_type, role, source, derivation
    FROM posts p JOIN templates t USING (template) JOIN media.manifest_objects USING (manifest_id);
INSERT INTO posts.posts
        (post_id, account, received_at, published_at, seq, envelope, signer_key_id, record,
         media_key_id, request_key_id, request_signature, request_method, request_path,
         request_query, request_body_hash, request_body, manifest_id)
    SELECT pg_temp.id('post', n), p.account, at, at, n, pg_temp.thin(envelope), key_id,
        pg_temp.thin(record), media_key_id, key_id, pg_temp.thin(request_signature),
        request_method, request_path, request_query, request_body_hash,
        CASE WHEN thin THEN '' ELSE request_body END,
        CASE WHEN manifest_id IS NOT NULL THEN pg_temp.id('manifest', n) END
    FROM ws_load.world, posts p JOIN templates t USING (template) ORDER BY n;

-- New posts have the most likes and comments.
CREATE TEMP TABLE likes AS
    SELECT DISTINCT floor(random() * pg_temp.accounts())::integer AS who,
        ceil(pg_temp.posts() * (1 - power(random(), 2)))::integer AS n
    FROM generate_series(1, pg_temp.accounts() * 50);
ANALYZE likes;
INSERT INTO social.liked_posts (post_id, author, like_total, likes_issued)
    SELECT pg_temp.id('post', n), account, all_of_it, all_of_it
    FROM (SELECT n, count(*) AS all_of_it FROM likes GROUP BY n) l JOIN posts USING (n);
INSERT INTO social.post_likes (liker, post_id, position)
    SELECT account, pg_temp.id('post', l.n), row_number() OVER (PARTITION BY l.n)
    FROM likes l JOIN ws_load.people p ON p.n = l.who;

-- Five comments for each account.
CREATE TEMP TABLE comments AS
    SELECT c, n, row_number() OVER (PARTITION BY n ORDER BY c) AS position
    FROM (SELECT c, ceil(pg_temp.posts() * (1 - power(random(), 2)))::integer AS n
          FROM generate_series(1, pg_temp.accounts() * 5) c) d;
INSERT INTO comments.commented_posts (post_id, post_account, last_position)
    SELECT pg_temp.id('post', n), account, last
    FROM (SELECT n, max(position) AS last FROM comments GROUP BY n) c JOIN posts USING (n);
INSERT INTO comments.comments
        (comment_id, account, post_id, post_account, state, received_at, envelope, signer_key_id,
         record, media_key_id, position, published_at)
    SELECT pg_temp.id('comment', c.c), a.account, pg_temp.id('post', c.n), p.account, 'published',
        p.at, pg_temp.thin(t.envelope), a.key_id, pg_temp.thin(t.record), t.media_key_id,
        c.position, p.at
    FROM comments c JOIN posts p USING (n)
    JOIN ws_load.people a ON a.n = c.c % pg_temp.accounts()
    CROSS JOIN (SELECT * FROM comments.comments LIMIT 1) t;

-- One account in twenty has a story, for a day after the fill.
INSERT INTO stories.stories (story_id, account, published_at, envelope, signer_key_id, record)
    SELECT pg_temp.id('story', n), p.account, pg_temp.now() - (random() * 3600)::integer,
        pg_temp.thin(t.envelope), key_id, pg_temp.thin(t.record)
    FROM ws_load.people p CROSS JOIN (SELECT * FROM stories.stories LIMIT 1) t WHERE n % 20 = 0;

-- What the files of other photos would take in the lists of hosted storage: no
-- post names these.
INSERT INTO storage.objects (content_id, retain_until, generation, size, media_type)
    SELECT id, 4102444800, substring(id, 2, 16), 480000, 1
    FROM (SELECT pg_temp.id('file', n) AS id FROM posts WHERE template > 3) f;
INSERT INTO storage.account_holds (content_id, account, retain_until, size)
    SELECT pg_temp.id('file', n), account, 4102444800, 480000 FROM posts WHERE template > 3;

-- One account in four blocks another that it does not follow, nor it.
INSERT INTO social.blocks (blocker, blocked, position)
    SELECT a.account, b.account, 1 FROM ws_load.people a JOIN ws_load.people b ON b.n = a.n + 2
    WHERE a.n % 4 = 1 AND NOT EXISTS (SELECT FROM follows f
        WHERE (f.a, f.b) IN ((a.n, b.n), (b.n, a.n)));
UPDATE social.accounts SET block_count = 1, blocks_issued = 1
    WHERE account IN (SELECT blocker FROM social.blocks);

-- Answers about every key that the hub no longer takes, so it signs each again
-- when somebody asks.
INSERT INTO directory.key_standings
        (key_id, account, signer_key_id, answered_at, certified_at, certificate_hash, answer)
    SELECT key_id, account, key_id, recorded_at, recorded_at, key_id, '' FROM identity.device_keys
    ON CONFLICT DO NOTHING;
INSERT INTO directory.root_key_statements
        (account, signer_key_id, answered_at, recorded_at, root_key_hash, answer)
    SELECT account, key_id, recorded_at, recorded_at, key_id, '' FROM identity.device_keys
    ON CONFLICT DO NOTHING;

-- Everybody watches the first copy.
UPDATE ws_load.world SET video = encode(pg_temp.id('post', 100), 'hex');
