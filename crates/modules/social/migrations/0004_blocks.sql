-- Blocks. A blocker blocks a blocked account: from then on neither
-- follows the other, and the blocked account cannot follow the blocker
-- until the block is lifted. Only the blocker reads their own blocks.
--
-- The block count is on the account's row in accounts, changed in the
-- same transaction as the block. The limit matches the following limit.

ALTER TABLE accounts ADD COLUMN block_count integer NOT NULL DEFAULT 0 CHECK (block_count >= 0);
ALTER TABLE accounts ADD COLUMN blocks_issued bigint NOT NULL DEFAULT 0 CHECK (blocks_issued >= block_count);

CREATE TABLE blocks (
    blocker bytea NOT NULL REFERENCES accounts (account),
    blocked bytea NOT NULL REFERENCES accounts (account),
    position bigint NOT NULL CHECK (position > 0),
    PRIMARY KEY (blocker, blocked),
    CHECK (blocker <> blocked),
    UNIQUE (blocker, position)
);

-- The erasure of an account removes blocks that name it. The primary key
-- covers the blocker; this index covers the blocked end.
CREATE INDEX blocks_by_blocked_blocker ON blocks (blocked, blocker);
