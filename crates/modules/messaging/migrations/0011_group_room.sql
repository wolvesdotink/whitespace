-- How many entries of a group wait in the queue of a member, and the bytes of
-- their data. The limit counts them for each group, so that one group cannot
-- take the room of the others. Whoever adds or removes entries moves both
-- along, and holds the row of the queue.
ALTER TABLE messaging.members
    ADD COLUMN waiting       BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN waiting_bytes BIGINT NOT NULL DEFAULT 0;
UPDATE messaging.members b SET waiting = w.entries, waiting_bytes = w.bytes
FROM (SELECT m.group_id, e.device_key_id, count(*) AS entries,
          sum(octet_length(m.data)) AS bytes
      FROM messaging.entries e JOIN messaging.messages m ON m.id = e.message_id
      GROUP BY m.group_id, e.device_key_id) w
WHERE w.group_id = b.group_id AND w.device_key_id = b.device_key_id;

ALTER TABLE messaging.queues DROP COLUMN waiting, DROP COLUMN waiting_bytes;
