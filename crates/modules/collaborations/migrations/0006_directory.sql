-- One row for each person who stands in the directory. topics holds words of
-- the fixed list, languages codes such as 'de', and work is 1 = paid,
-- 2 = unpaid, 3 = both. band counts the steps of ws_core::FollowerBand from 0,
-- as the social module gave it on joining or in the first round of band_month.
CREATE TABLE directory (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16),
    topics text[] NOT NULL CHECK (cardinality(topics) BETWEEN 1 AND 3),
    languages text[] NOT NULL CHECK (cardinality(languages) BETWEEN 1 AND 5),
    work smallint NOT NULL CHECK (work IN (1, 2, 3)),
    band smallint NOT NULL CHECK (band BETWEEN 0 AND 4),
    band_month date NOT NULL
);
