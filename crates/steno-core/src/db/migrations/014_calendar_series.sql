-- Calendar series of projects (issue #116): every occurrence of a recurring calendar event whose
-- series is linked to a project joins it. `meeting_context.event_series` / `event_title`: the
-- series (as the sidecar gives it) and title of the event a meeting was linked to.
ALTER TABLE meeting_context ADD COLUMN event_series TEXT;
ALTER TABLE meeting_context ADD COLUMN event_title TEXT;
CREATE TABLE project_series (
  series TEXT PRIMARY KEY,
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  title TEXT NOT NULL DEFAULT '',
  added_at TEXT NOT NULL);
CREATE INDEX project_series_project ON project_series(project_id);
