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

-- Accounts whose deletion the identity module accepted and whose events
-- the outbox still holds. The row goes once every handler is done with
-- every event that names the account, together with those events.
CREATE TABLE erasures (
    account bytea PRIMARY KEY CHECK (length(account) = 16),
    requested_at timestamptz NOT NULL DEFAULT now()
);
