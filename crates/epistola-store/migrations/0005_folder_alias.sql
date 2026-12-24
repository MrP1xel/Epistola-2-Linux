-- Rôle que ce dossier double (« Sent » à côté d'« Éléments envoyés »). Son courrier s'affiche avec l'autre.
ALTER TABLE folders ADD COLUMN alias TEXT;
