-- A removed repository's id is never given to another one (issue #189). With a plain
-- `INTEGER PRIMARY KEY`, SQLite gives the next repository the id of the last one removed, and a
-- project allowlist still holding it (`projects.repo_ids`) would read a repository the user never
-- chose for it. `AUTOINCREMENT` needs the table to be rebuilt; nothing references it.
CREATE TABLE repos_new (
  id INTEGER PRIMARY KEY AUTOINCREMENT, label TEXT, path TEXT UNIQUE,
  use_live INTEGER DEFAULT 1, use_correlation INTEGER DEFAULT 1, exclude_globs TEXT);
INSERT INTO repos_new (id, label, path, use_live, use_correlation, exclude_globs)
  SELECT id, label, path, use_live, use_correlation, exclude_globs FROM repos;
DROP TABLE repos;
ALTER TABLE repos_new RENAME TO repos;
-- Ids of repositories removed before this version leave the projects' allowlists: one larger than
-- every id left could still be given once more. An allowlist left empty reads no repository (`[]`,
-- never `NULL`, which means all of them); one that cannot be decoded is left as it is (it fails closed).
UPDATE projects
  SET repo_ids = (SELECT json_group_array(value) FROM
    (SELECT value FROM json_each(projects.repo_ids) WHERE value IN (SELECT id FROM repos) ORDER BY key))
  WHERE json_valid(repo_ids) AND json_type(repo_ids) = 'array'
    AND EXISTS (SELECT 1 FROM json_each(projects.repo_ids) WHERE value NOT IN (SELECT id FROM repos));
