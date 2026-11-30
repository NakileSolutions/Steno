-- Per-project settings (issue #116). Each one narrows the global settings, never widens them:
-- readable repositories and connectors among those checked in Settings (JSON arrays, NULL =
-- all of them), correlation mode (NULL = the meeting's), confidential project (its meetings are
-- confidential), transcript retention in days (NULL = the settings', never longer).
ALTER TABLE projects ADD COLUMN repo_ids TEXT;
ALTER TABLE projects ADD COLUMN connectors TEXT;
ALTER TABLE projects ADD COLUMN correlation TEXT;
ALTER TABLE projects ADD COLUMN confidential INTEGER NOT NULL DEFAULT 0;
ALTER TABLE projects ADD COLUMN retention_days INTEGER;
