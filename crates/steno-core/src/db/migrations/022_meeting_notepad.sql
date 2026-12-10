-- Notepad during the meeting (issue #944): the existing notes get their place on the transcript
-- timeline, a kind, and the aside flag; and they become searchable.
-- `at_s`: seconds on the transcript's timeline (the same base as `segments.t0`) when the note was
-- started while listening; NULL for a note added after the meeting.
-- `kind`: `text` (a line typed or dictated) or `mark` ("mark this moment": `at_s` is the point,
-- the text an optional label).
-- `private`: typed during an aside; kept for the user, never in the summary, exports, shared files,
-- search results for the agent or the MCP server.
ALTER TABLE notes ADD COLUMN at_s REAL;
ALTER TABLE notes ADD COLUMN kind TEXT NOT NULL DEFAULT 'text';
ALTER TABLE notes ADD COLUMN private INTEGER NOT NULL DEFAULT 0;

CREATE VIRTUAL TABLE notes_fts USING fts5(
  text, content='notes', content_rowid='id', tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER notes_ai AFTER INSERT ON notes BEGIN
  INSERT INTO notes_fts(rowid, text) VALUES (new.id, coalesce(new.text, ''));
END;
CREATE TRIGGER notes_ad AFTER DELETE ON notes BEGIN
  INSERT INTO notes_fts(notes_fts, rowid, text) VALUES ('delete', old.id, coalesce(old.text, ''));
END;
CREATE TRIGGER notes_au AFTER UPDATE OF text ON notes BEGIN
  INSERT INTO notes_fts(notes_fts, rowid, text) VALUES ('delete', old.id, coalesce(old.text, ''));
  INSERT INTO notes_fts(rowid, text) VALUES (new.id, coalesce(new.text, ''));
END;
INSERT INTO notes_fts(rowid, text) SELECT id, coalesce(text, '') FROM notes;
