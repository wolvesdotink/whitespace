-- The records of the profiles module. Times are whole seconds since the
-- Unix epoch, read from the module clock.
--
-- There is no column for an avatar yet. Media arrives with hosted storage,
-- and the avatar will then be a new nullable column of profiles.

-- The module clock. One row. Its value is the largest clock reading any
-- transaction has stored. A reading is the larger of the system time and
-- this value, so the clock never goes back.
CREATE TABLE clock (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    value bigint NOT NULL CHECK (value >= 0)
);
INSERT INTO clock (singleton, value) VALUES (true, 0);

-- One row for every account that has or had a profile. Every writing
-- transaction locks the account's row first (SELECT ... FOR UPDATE, after
-- inserting it if it is missing), so the writes of one account happen one
-- after the other. handle_changed_at is when the account last took a
-- handle other than its current one, NULL if it never did. The first
-- handle of an account does not count as a change.
CREATE TABLE accounts (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16),
    handle_changed_at bigint CHECK (handle_changed_at >= 0)
);

-- Every handle that is in use or held, one row each. The primary key is
-- what makes handles unique. held_until is NULL for the handle of the
-- account's profile. Otherwise the handle is held for the account until
-- then: nobody else can take it, and the account can take it back. A row
-- whose hold ended may be deleted, or taken over by another account.
--
-- The check repeats the shape rules of src/fields.rs, as a last line of
-- defence. The reserved list is not repeated here.
CREATE TABLE handles (
    handle text PRIMARY KEY CHECK (
        handle ~ '^[a-z0-9][a-z0-9_.]{1,28}[a-z0-9]$' AND strpos(handle, '..') = 0
    ),
    account bytea NOT NULL REFERENCES accounts (account),
    held_until bigint CHECK (held_until >= 0),
    UNIQUE (account, handle)
);
CREATE INDEX handles_held_until ON handles (held_until) WHERE held_until IS NOT NULL;
CREATE INDEX handles_account ON handles (account);

-- A profile: the public face of an account. At most one per account. Its
-- handle is a row of handles that belongs to the same account.
CREATE TABLE profiles (
    account bytea PRIMARY KEY REFERENCES accounts (account),
    handle text NOT NULL UNIQUE,
    display_name text NOT NULL CHECK (display_name <> ''),
    bio text CHECK (bio <> ''),
    created_at bigint NOT NULL CHECK (created_at >= 0),
    updated_at bigint NOT NULL CHECK (updated_at >= created_at),
    FOREIGN KEY (account, handle) REFERENCES handles (account, handle)
);
