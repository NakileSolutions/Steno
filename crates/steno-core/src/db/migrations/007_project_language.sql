-- Spoken language of a project's meetings (ISO 639-1 code, NULL = the settings'): live
-- transcription, end-of-meeting retranscription and summary (issue #116).
ALTER TABLE projects ADD COLUMN language TEXT;
