-- Extracts of a meeting (issue #947): a passage of the transcript the user saves to keep or pass on.
-- An extract points at its sentences (`extract_segments`), never copies their text: a sentence
-- retranscribed or a speaker renamed shows in the extract as it is now. `t0` and `t1` (seconds on
-- the transcript's timeline, the base of `segments.t0`; NULL when its sentences have no time) are the
-- passage's start and end: when every sentence it pointed at was replaced (a newer `.steno` file of
-- an imported meeting rewrites its transcript), it points again at the sentences of that time range.
-- `title`: the user's optional one-line title or comment (NULL: none). `share_id`: the extract's own
-- `.steno` file, given at its first export. Deleting the meeting deletes its extracts; making it
-- confidential deletes them too (`db/privacy.rs`).
CREATE TABLE extracts (
  id INTEGER PRIMARY KEY,
  meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
  t0 REAL,
  t1 REAL,
  title TEXT,
  share_id TEXT UNIQUE,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX idx_extracts_meeting ON extracts(meeting_id);

CREATE TABLE extract_segments (
  extract_id INTEGER NOT NULL REFERENCES extracts(id) ON DELETE CASCADE,
  segment_id INTEGER NOT NULL REFERENCES segments(id) ON DELETE CASCADE,
  PRIMARY KEY (extract_id, segment_id)
);
CREATE INDEX idx_extract_segments_segment ON extract_segments(segment_id);

CREATE VIRTUAL TABLE extracts_fts USING fts5(
  title, content='extracts', content_rowid='id', tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER extracts_ai AFTER INSERT ON extracts BEGIN
  INSERT INTO extracts_fts(rowid, title) VALUES (new.id, coalesce(new.title, ''));
END;
CREATE TRIGGER extracts_ad AFTER DELETE ON extracts BEGIN
  INSERT INTO extracts_fts(extracts_fts, rowid, title) VALUES ('delete', old.id, coalesce(old.title, ''));
END;
CREATE TRIGGER extracts_au AFTER UPDATE OF title ON extracts BEGIN
  INSERT INTO extracts_fts(extracts_fts, rowid, title) VALUES ('delete', old.id, coalesce(old.title, ''));
  INSERT INTO extracts_fts(rowid, title) VALUES (new.id, coalesce(new.title, ''));
END;
