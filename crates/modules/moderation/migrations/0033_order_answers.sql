-- When a moderator had sent the authority the answer to an order, or said that
-- no authority ordered this, and who.
ALTER TABLE orders
    ADD COLUMN answered_at bigint,
    ADD COLUMN answered_by bytea CHECK (octet_length(answered_by) = 16),
    ADD COLUMN not_an_order boolean NOT NULL DEFAULT false,
    ADD CHECK ((answered_at IS NULL) = (answered_by IS NULL)),
    ADD CHECK (answered_at IS NOT NULL OR NOT not_an_order);
