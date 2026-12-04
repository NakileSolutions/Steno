-- `.steno` meeting files merged into one of the recipient's meetings (issue #539). `share_id`: the
-- file's meeting (a file goes into one meeting at most: opened again, it opens that meeting), and
-- `meeting_id` the meeting it was merged into. `merged_from` (the sender's name, NULL when the file
-- gave none), `merged_at` (when it was first merged) and `exported_at` (when the merged file was
-- written: compared with a newer file of the same meeting, which merges again). `labels`: JSON object
-- from the file's speaker labels to the labels their sentences took in the meeting, so that a newer
-- file of the same meeting gives them the same ones. Deleting the meeting deletes its rows.
CREATE TABLE meeting_merges (
  share_id TEXT PRIMARY KEY,
  meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
  merged_from TEXT,
  merged_at TEXT NOT NULL,
  exported_at TEXT NOT NULL,
  labels TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX idx_meeting_merges_meeting ON meeting_merges(meeting_id);
-- Decisions, actions and summary references a merge added: the share id of the file they came from
-- (NULL for every other one). A summary or a correlation written again keeps them.
ALTER TABLE decisions ADD COLUMN merged_from TEXT;
ALTER TABLE actions ADD COLUMN merged_from TEXT;
ALTER TABLE report_refs ADD COLUMN merged_from TEXT;
