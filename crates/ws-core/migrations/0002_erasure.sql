-- Account erasure in the outbox. src/erasure.rs describes how these tables
-- are used. This runs with search_path set to ws_core.

-- Every account an event names, as Event::accounts lists it. publish()
-- writes these rows in the statement that writes the event.
CREATE TABLE event_accounts (
    event_id uuid NOT NULL REFERENCES events (id) ON DELETE CASCADE,
    account bytea NOT NULL CHECK (length(account) = 16),
    PRIMARY KEY (account, event_id)
);

CREATE INDEX event_accounts_event_idx ON event_accounts (event_id);

-- Whether the writer of the event recorded its accounts in event_accounts.
-- publish() sets it to true. The column has no default, so a writer built
-- before this migration, which inserts an event without naming the
-- column, fails, and its transaction rolls back with the domain change
-- it belongs to. No event can then land without its accounts while old
-- and new processes run side by side.
--
-- Events stored before this migration get true here. The migration of the
-- module that owns their topic records their accounts from the payload,
-- before any new code serves: ws-core's migrations run first, then each
-- module's. Until then they are only stored, and no erasure can be
-- requested, because the identity module's deletion arrives with its own
-- migration.
ALTER TABLE events ADD COLUMN accounts_recorded boolean NOT NULL DEFAULT true;
ALTER TABLE events ALTER COLUMN accounts_recorded DROP DEFAULT;

-- Accounts whose deletion the identity module accepted and whose events
-- the outbox still holds. The row goes once every handler is done with
-- every event that names the account, together with those events.
CREATE TABLE erasures (
    account bytea PRIMARY KEY CHECK (length(account) = 16),
    requested_at timestamptz NOT NULL DEFAULT now()
);
