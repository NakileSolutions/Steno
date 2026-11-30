-- Agent of a project's meetings (issue #116): agent, model and reasoning effort per use
-- (`search`, `summary`, `quick`), as JSON; empty fields and NULL = the settings'.
ALTER TABLE projects ADD COLUMN agent TEXT;
