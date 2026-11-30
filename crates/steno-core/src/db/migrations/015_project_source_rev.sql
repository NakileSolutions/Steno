-- Privacy of what is derived from a project's meetings (issue #151). `projects.source_rev`: raised
-- each time a meeting stops being readable for the project (made confidential, deleted, moved out),
-- so a run that started before cannot save what it derived. `project_status.inputs`: the summaries
-- the status was written from, as `<count>:<sum of versions>` (NULL = written before this column).
ALTER TABLE projects ADD COLUMN source_rev INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project_status ADD COLUMN inputs TEXT;
-- Project whose meetings an answer may quote, and its source revision when it was asked: once the
-- revision has changed, the answer is not sent again (NULL = quotes no project). No foreign key: a
-- deleted project matches no revision.
ALTER TABLE requests ADD COLUMN context_project INTEGER;
ALTER TABLE requests ADD COLUMN context_rev INTEGER;
-- The claim a running job was started under: only that run may record how it ended, even when the
-- row's id was given to another job meanwhile.
ALTER TABLE jobs ADD COLUMN claim TEXT;
-- A meeting of a confidential project is confidential.
UPDATE meetings SET confidential = 1
  WHERE confidential = 0 AND project_id IN (SELECT id FROM projects WHERE confidential = 1);
-- Nothing recorded, until now, which meetings a status, an action check, an agent session or an answer
-- came from: any of them may hold what was made confidential, deleted or moved since, also in a meeting
-- that left its project or whose project is gone. The status is written again after the next summary,
-- as before; checks can be asked again; sessions start anew; answers stay, but are not sent again.
-- Someone who never had a project (no id ever given in `projects`) loses nothing.
UPDATE project_status SET markdown = '', context_proposal = NULL;
UPDATE actions SET check_status = NULL, check_evidence = NULL, check_url = NULL, checked_at = NULL WHERE check_status IS NOT NULL;
UPDATE meetings SET agent_session_id = NULL
  WHERE agent_session_id IS NOT NULL AND EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'projects');
UPDATE requests SET context_project = COALESCE((SELECT project_id FROM meetings WHERE id = requests.meeting_id), 0), context_rev = -1
  WHERE meeting_id IS NOT NULL AND intent IN ('search', 'check', 'recap') AND EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'projects');
-- A change of project or confidentiality looks rows up by meeting, once per meeting.
CREATE INDEX actions_meeting ON actions(meeting_id);
CREATE INDEX jobs_meeting ON jobs(meeting_id);
