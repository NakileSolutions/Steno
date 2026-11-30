-- Replaced decisions (issue #116): a later meeting of the project took a decision that replaces or
-- contradicts this one. `replaced_in`: that meeting (NULL again if it is deleted, and the decision
-- is valid again); `replaced_by`: the new decision's text; `replaced_at`: when it was marked.
ALTER TABLE decisions ADD COLUMN replaced_in TEXT REFERENCES meetings(id) ON DELETE SET NULL;
ALTER TABLE decisions ADD COLUMN replaced_by TEXT;
ALTER TABLE decisions ADD COLUMN replaced_at TEXT;
