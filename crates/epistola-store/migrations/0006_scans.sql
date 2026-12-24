-- Verdict de l'antivirus par empreinte : un même fichier n'est analysé qu'une fois.
CREATE TABLE scans (
  sha256     TEXT PRIMARY KEY,
  verdict    TEXT NOT NULL CHECK (verdict IN ('clean','infected','skipped')),
  detail     TEXT,                         -- nom du virus, ou raison de l'absence d'analyse
  signatures INTEGER NOT NULL,             -- version des définitions
  scanned_at INTEGER NOT NULL
) WITHOUT ROWID;
ALTER TABLE attachments ADD COLUMN sha256 TEXT;      -- '' : fichier absent du disque
ALTER TABLE attachments ADD COLUMN warnings TEXT;    -- JSON, signes de danger sans virus connu
CREATE INDEX attachments_sha256 ON attachments(sha256);
