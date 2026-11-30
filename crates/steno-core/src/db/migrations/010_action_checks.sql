-- Agent check of an open action (issue #116): the status the agent proposes from the project's
-- readable sources (`done`, `in_progress`, `not_started`, `unknown`), its evidence, an optional
-- link and when it was checked. Only a suggestion: the user confirms; NULL = never checked.
ALTER TABLE actions ADD COLUMN check_status TEXT;
ALTER TABLE actions ADD COLUMN check_evidence TEXT;
ALTER TABLE actions ADD COLUMN check_url TEXT;
ALTER TABLE actions ADD COLUMN checked_at TEXT;
