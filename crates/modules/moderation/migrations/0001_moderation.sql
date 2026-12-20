-- The records of the moderation module: the cases moderators work on and
-- the reports that open them. Times are whole seconds since the Unix
-- epoch, read from the database clock.

-- A case names one piece of content. Only 'post' exists so far, named by
-- its author and its post id. A state other than 'open' comes with
-- decisions, a later change.
CREATE TABLE cases (
    case_id bytea PRIMARY KEY CHECK (octet_length(case_id) = 16),
    -- The queue's order within a group: the order in which cases opened.
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    kind text NOT NULL CHECK (kind IN ('post')),
    author bytea NOT NULL CHECK (octet_length(author) = 16),
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    state text NOT NULL CHECK (state IN ('open')),
    opened_at bigint NOT NULL CHECK (opened_at >= 0)
);

-- One open case per piece of content, also for reports that arrive at the
-- same moment: a report opens the case or joins it in one statement.
CREATE UNIQUE INDEX one_open_case ON cases (kind, content_id) WHERE state = 'open';

-- A report of a signed-in person. The reporter's account id goes when the
-- account is deleted; the rest stays with the case. The name and email
-- address are those of article 16(2) of the Digital Services Act, asked
-- only of a report on the ground 'illegal' outside the category
-- 'child_sexual_abuse'. An 'illegal' report exists only with the
-- reporter's statement of good faith, so the ground stands for it.
CREATE TABLE reports (
    report_id bytea PRIMARY KEY CHECK (octet_length(report_id) = 16),
    case_id bytea NOT NULL REFERENCES cases,
    -- The order in which the hub received the reports.
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    reporter bytea CHECK (octet_length(reporter) = 16),
    received_at bigint NOT NULL CHECK (received_at >= 0),
    category text NOT NULL CHECK (category IN (
        'violence_or_threat', 'harassment', 'hate', 'sexual_content',
        'child_sexual_abuse', 'self_harm', 'fraud', 'intellectual_property',
        'privacy', 'spam', 'other'
    )),
    ground text NOT NULL CHECK (ground IN ('illegal', 'guideline')),
    explanation text NOT NULL CHECK (char_length(explanation) BETWEEN 1 AND 2000),
    name text CHECK (char_length(name) BETWEEN 1 AND 200),
    email text CHECK (char_length(email) BETWEEN 3 AND 254),
    CHECK ((name IS NULL) = (email IS NULL)),
    CHECK (name IS NULL OR (ground = 'illegal' AND category <> 'child_sexual_abuse')),
    -- One report per account and case: a repeated report converges on the
    -- first. Rows without a reporter never conflict.
    UNIQUE (case_id, reporter)
);

-- An account's own reports, for the export and the account deletion.
CREATE INDEX reports_by_reporter ON reports (reporter) WHERE reporter IS NOT NULL;
