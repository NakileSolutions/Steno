-- Meetings shared as `.steno` files (issue #539). `share_id`: a random UUID given to a meeting the
-- first time it is exported (or read from the file it was imported from), so that a second export of
-- the same meeting is recognised on import. For an imported meeting: `imported_from` (the sender's
-- name, NULL when the file gave none), `imported_at` (when it was imported) and `exported_at` (when
-- the file was written: its revision, compared with a newer file of the same meeting); all three are
-- NULL for the user's own meeting. Deleting the meeting deletes its row.
CREATE TABLE meeting_shares (
  meeting_id TEXT PRIMARY KEY REFERENCES meetings(id) ON DELETE CASCADE,
  share_id TEXT NOT NULL UNIQUE,
  imported_from TEXT,
  imported_at TEXT,
  exported_at TEXT
);
