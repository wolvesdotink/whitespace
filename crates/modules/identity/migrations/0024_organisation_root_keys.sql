-- The owner in whose request the hub took a change of an organisation's root
-- key, section 20.6 of docs/protocol/identity.md. The organisation's owners and
-- admins read it. Null for a person's own change, and once that owner's
-- account is gone.
ALTER TABLE root_key_changes
    ADD COLUMN changed_by bytea CHECK (octet_length(changed_by) = 16);
CREATE INDEX root_key_changes_by ON root_key_changes (changed_by)
    WHERE changed_by IS NOT NULL;
