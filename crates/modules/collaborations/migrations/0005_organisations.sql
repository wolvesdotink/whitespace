-- Whether each side is an organisation, for which its owners and admins sign.
-- An account never changes that, so this copy cannot differ from it, and it
-- outlives the account of a side. Before this only people could ask or be asked.
ALTER TABLE requests
    ADD COLUMN sender_is_organisation boolean NOT NULL DEFAULT false,
    ADD COLUMN recipient_is_organisation boolean NOT NULL DEFAULT false;
