-- The queue asks of every open case whether one of its reports names an
-- urgent category and whether one says `illegal`.
CREATE INDEX reports_by_category ON reports (case_id, category);
CREATE INDEX illegal_reports ON reports (case_id) WHERE ground = 'illegal';
