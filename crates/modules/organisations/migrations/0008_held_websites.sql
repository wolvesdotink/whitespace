-- The websites a moderation case holds since its decision removed the page of
-- an organisation: no organisation is verified with one until every case that
-- holds it is lifted. A website stands here without a leading `www.`, for both
-- forms. The rows name no organisation, because they outlast it.
CREATE TABLE held_websites (
    website text NOT NULL,
    case_id bytea NOT NULL CHECK (octet_length(case_id) = 16),
    PRIMARY KEY (website, case_id)
);
