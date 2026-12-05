-- Where an action comes from, so that a summary written again keeps the user's progress (issue #188).
-- `source`: `summary` (written by its meeting's summary) or `user` (noted by voice or typed while
-- listening); a summary written again never deletes the user's. An action saved before is the
-- user's when a note of its meeting has the same text (such an action was noted with it).
-- `due_restated`: 1 when a later meeting's summary restated the action with a new due date; the
-- action's own summary written again keeps that date. 0 = the date its own summary gave.
ALTER TABLE actions ADD COLUMN source TEXT NOT NULL DEFAULT 'summary';
ALTER TABLE actions ADD COLUMN due_restated INTEGER NOT NULL DEFAULT 0;
UPDATE actions SET source = 'user'
 WHERE merged_from IS NULL
   AND EXISTS (SELECT 1 FROM notes n WHERE n.meeting_id = actions.meeting_id AND n.text = actions.text);
