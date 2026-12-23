-- The links of the page of an organisation, in the order its page shows them.
ALTER TABLE organisations ADD COLUMN links text[] NOT NULL DEFAULT '{}';
