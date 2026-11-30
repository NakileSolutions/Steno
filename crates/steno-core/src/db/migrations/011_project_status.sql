-- Project status (issue #116): a short summary of where the project stands, written by the agent
-- from the project's recent summaries, open actions and decisions, and kept up to date after each
-- new summary once the user asked for it. `context_proposal`: an update of the base context the
-- agent suggests, applied only if the user accepts it (NULL = none).
CREATE TABLE project_status (
  project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
  markdown TEXT NOT NULL DEFAULT '',
  updated_at TEXT NOT NULL,
  context_proposal TEXT);
