-- The atomic step of section 11 of docs/protocol/identity.md for a request of
-- a device key that the hub knows, in one call.
--
-- VOLATILE, and so at READ COMMITTED each statement in here takes a snapshot
-- of its own, as a statement that the hub sends does. All that is read after
-- the key's lock therefore sees what committed before the lock was granted:
-- a revocation, a suspension, a nonce, the clock. Joined into one statement,
-- the same reads would use the snapshot from before the lock.
--
-- It never waits for the key. The caller read `system_time` before the call,
-- and after a wait that time would be stale. Where it could not take the lock,
-- it changes nothing and answers 'locked', and the caller waits for the lock in
-- a transaction, reads the time again and calls with `waited`.
CREATE FUNCTION accept_request(
    signer bytea,
    signer_account bytea,
    request_nonce bytea,
    request_expires_at bigint,
    system_time bigint,
    takes_paused boolean,
    waited boolean,
    OUT outcome text,
    OUT closed boolean,
    OUT suspended_until bigint
) LANGUAGE plpgsql VOLATILE AS $$
DECLARE
    owner bytea;
    reading bigint;
    revoked boolean;
    due boolean;
BEGIN
    -- At any other level the statements below would share one snapshot.
    IF current_setting('transaction_isolation') <> 'read committed' THEN
        outcome := 'locked';
        RETURN;
    END IF;
    SELECT d.account INTO owner FROM identity.device_keys d
        WHERE d.key_id = signer FOR NO KEY UPDATE SKIP LOCKED;
    -- Somebody holds the key, or it went with its account.
    IF NOT FOUND AND NOT waited THEN
        outcome := 'locked';
        RETURN;
    END IF;

    -- The hub clock. The first statement can wait for another writer, whose
    -- value only a second one is sure to see.
    UPDATE identity.clock SET value = system_time WHERE value < system_time;
    SELECT c.value INTO STRICT reading FROM identity.clock c;

    -- A root key change records the revocation of every key that does not go on
    -- (section 9.6), so a key without one was certified for the current one.
    SELECT EXISTS (SELECT 1 FROM identity.revocations r WHERE r.key_id = signer),
           (SELECT w.due_at <= reading FROM identity.waiting_revocations w WHERE w.key_id = signer)
        INTO revoked, due;
    IF reading > request_expires_at THEN
        outcome := 'expired';
    ELSIF owner IS DISTINCT FROM signer_account OR revoked OR due IS TRUE THEN
        outcome := 'revoked';
    ELSIF due IS NOT NULL AND NOT takes_paused THEN
        outcome := 'paused';
    ELSE
        DELETE FROM identity.replay_records p WHERE p.key_id = signer AND p.expires_at < reading;
        INSERT INTO identity.replay_records (key_id, nonce, expires_at)
            VALUES (signer, request_nonce, request_expires_at) ON CONFLICT DO NOTHING;
        outcome := CASE WHEN FOUND THEN 'accepted' ELSE 'replayed' END;
    END IF;

    IF outcome = 'accepted' THEN
        SELECT coalesce(bool_or(s.ends_at IS NULL), false), max(s.ends_at)
            INTO closed, suspended_until
            FROM identity.suspensions s
            WHERE s.account = signer_account AND (s.ends_at IS NULL OR s.ends_at > reading);
    END IF;
END
$$;
