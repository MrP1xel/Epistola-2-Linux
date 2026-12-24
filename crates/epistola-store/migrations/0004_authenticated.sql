-- Expéditeur vérifié par le serveur de réception ; NULL : inconnu.
ALTER TABLE messages ADD COLUMN authenticated INTEGER;
