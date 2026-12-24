-- « icon:home », « image:mer » ou « file:/chemin » ; NULL : l'initiale du nom.
ALTER TABLE accounts ADD COLUMN avatar TEXT;

CREATE TABLE signatures (
  id            INTEGER PRIMARY KEY,
  name          TEXT NOT NULL,
  body          TEXT NOT NULL
);
