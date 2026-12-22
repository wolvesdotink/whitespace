-- Who sent an application message, from the signed request. Null for any
-- other kind.
ALTER TABLE messaging.messages
    ADD COLUMN sender_account BYTEA,
    ADD COLUMN sender_device  BYTEA;

-- How many entries wait in the queue and the bytes of their data, so that a
-- message does not count up to 10,000 entries for each device it goes to.
-- Whoever adds or removes entries moves both along.
ALTER TABLE messaging.queues
    ADD COLUMN waiting       BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN waiting_bytes BIGINT NOT NULL DEFAULT 0;
UPDATE messaging.queues q SET waiting = w.entries, waiting_bytes = w.bytes
FROM (SELECT e.device_key_id, count(*) AS entries, sum(octet_length(m.data)) AS bytes
      FROM messaging.entries e JOIN messaging.messages m ON m.id = e.message_id
      GROUP BY e.device_key_id) w
WHERE w.device_key_id = q.device_key_id;
