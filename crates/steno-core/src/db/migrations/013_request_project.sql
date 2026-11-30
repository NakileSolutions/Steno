-- Question about one project's meetings (issue #116): the history search and the summaries sent
-- to the agent are limited to that project. NULL = all meetings (as before), or the project was
-- deleted since.
ALTER TABLE requests ADD COLUMN project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL;
