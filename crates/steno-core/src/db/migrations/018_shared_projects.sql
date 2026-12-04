-- Projects shared as `.steno` files (issue #539), as `meeting_shares` does for meetings.
-- `share_id`: a random UUID given to a project the first time it is exported (or read from the file
-- it was imported from, or from the file whose meetings it took in first), so that a later file of
-- the same project is recognised on import. For a project that came from a file: `imported_from`
-- (the sender's name, NULL when the file gave none), `imported_at` (when it was imported) and
-- `exported_at` (when that file was written); all three are NULL for the user's own project.
-- Deleting the project deletes its row.
CREATE TABLE project_shares (
  project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
  share_id TEXT NOT NULL UNIQUE,
  imported_from TEXT,
  imported_at TEXT,
  exported_at TEXT
);
