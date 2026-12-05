-- Rows of a meeting looked up by meeting (its page, its summary, the counters of the meeting and
-- project lists) and the foreign key actions of a meeting delete (`ON DELETE CASCADE`, and
-- `ON DELETE SET NULL` for `decisions.replaced_in`) scanned the whole table (issue #194).
CREATE INDEX IF NOT EXISTS decisions_meeting ON decisions(meeting_id);
CREATE INDEX IF NOT EXISTS decisions_replaced_in ON decisions(replaced_in);
CREATE INDEX IF NOT EXISTS notes_meeting ON notes(meeting_id);
CREATE INDEX IF NOT EXISTS report_refs_meeting ON report_refs(meeting_id);
CREATE INDEX IF NOT EXISTS drafts_meeting ON drafts(meeting_id);
