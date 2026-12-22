-- The hub's tag on an application message (messaging section 12.2). Null for
-- any other kind, and for a message from before this column.
ALTER TABLE messaging.messages ADD COLUMN tag BYTEA;
