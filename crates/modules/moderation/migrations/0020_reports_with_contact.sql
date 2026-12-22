-- The worker looks every hour for the few reports that still hold a name and
-- an email address, and no report is ever deleted.
CREATE INDEX reports_with_contact ON reports (report_id) WHERE name IS NOT NULL;
