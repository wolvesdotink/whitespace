-- The legal notice of an organisation, its website and the code that proves
-- the website, and which organisation each website is verified for.

ALTER TABLE organisations
    ADD COLUMN legal_entity text,
    ADD COLUMN legal_address text,
    ADD COLUMN legal_contact text,
    ADD CHECK (num_nulls(legal_entity, legal_address, legal_contact) IN (0, 3)),
    -- An https origin. Many organisations may name one website.
    ADD COLUMN website text,
    -- Drawn for this organisation and this website.
    ADD COLUMN website_code text,
    ADD CHECK (num_nulls(website, website_code) IN (0, 2)),
    -- When the hub last started to fetch the code, from any website.
    ADD COLUMN website_checked_at timestamptz;

-- An organisation is verified while it has a row here: for the website it
-- names, and with a legal notice. A website is verified for one organisation.
CREATE TABLE verified_websites (
    website text PRIMARY KEY,
    organisation bytea NOT NULL UNIQUE REFERENCES organisations (id) ON DELETE CASCADE,
    verified_at timestamptz NOT NULL DEFAULT now()
);
