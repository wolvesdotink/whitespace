-- The owners of an organisation read the decisions about it.
CREATE INDEX cases_by_organisation ON cases (organisation) WHERE organisation IS NOT NULL;
