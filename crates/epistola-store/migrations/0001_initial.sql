CREATE TABLE accounts (
  id            INTEGER PRIMARY KEY,
  address       TEXT NOT NULL UNIQUE,
  display_name  TEXT,
  short_label   TEXT NOT NULL,             -- nom court sous l'avatar
  color         TEXT NOT NULL,             -- hex avatar
  imap_host     TEXT NOT NULL, imap_port INTEGER NOT NULL DEFAULT 993,
  smtp_host     TEXT NOT NULL, smtp_port INTEGER NOT NULL DEFAULT 465,
  imap_security TEXT NOT NULL DEFAULT 'tls' CHECK (imap_security IN ('tls','starttls','plain')),
  smtp_security TEXT NOT NULL DEFAULT 'tls' CHECK (smtp_security IN ('tls','starttls','plain')),
  login         TEXT NOT NULL,             -- identifiant, souvent l'adresse
  auth_kind     TEXT NOT NULL CHECK (auth_kind IN ('oauth2','password')),
  secret_ref    TEXT NOT NULL,             -- référence trousseau, jamais le secret
  is_gmail      INTEGER NOT NULL DEFAULT 0,
  sort_order    INTEGER NOT NULL,
  enabled       INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE folders (
  id            INTEGER PRIMARY KEY,
  account_id    INTEGER REFERENCES accounts(id) ON DELETE CASCADE,  -- NULL = dossier local
  is_local      INTEGER NOT NULL DEFAULT 0,  -- dossier local, hors serveur (P0, §12.2)
  subscribed    INTEGER NOT NULL DEFAULT 1,  -- abonnement IMAP
  retention_days INTEGER,                    -- purge auto Corbeille/Pourriel si défini
  imap_path     TEXT,                      -- chemin IMAP brut ; NULL si dossier local
  display_name  TEXT NOT NULL,
  role          TEXT CHECK (role IN
                  ('inbox','sent','drafts','trash','spam','archive','all')),
  is_label      INTEGER NOT NULL DEFAULT 0,  -- libellé Gmail vs dossier
  uidvalidity   INTEGER,
  uidnext       INTEGER,
  highest_modseq INTEGER,                  -- CONDSTORE
  last_sync_at  INTEGER,                   -- epoch s
  unread_count  INTEGER NOT NULL DEFAULT 0,  -- dénormalisé, recalculé
  total_count   INTEGER NOT NULL DEFAULT 0,
  UNIQUE (account_id, imap_path)
);

CREATE TABLE threads (
  id            INTEGER PRIMARY KEY,
  account_id    INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  subject_norm  TEXT NOT NULL,             -- sujet sans Re:/Tr:/Fwd:
  last_date     INTEGER NOT NULL
);

CREATE TABLE messages (
  id            INTEGER PRIMARY KEY,       -- id local, identité UI
  account_id    INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  folder_id     INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
  uid           INTEGER,                   -- UID IMAP dans folder_id, NULL si local
  local_uuid    TEXT,                      -- identité des messages locaux/importés
  gmail_msgid   INTEGER,                   -- X-GM-MSGID si Gmail, dédup libellés
  message_id    TEXT,                      -- en-tête Message-ID
  thread_id     INTEGER REFERENCES threads(id),
  from_name     TEXT, from_addr TEXT NOT NULL,
  to_addrs      TEXT NOT NULL DEFAULT '[]',   -- JSON
  cc_addrs      TEXT NOT NULL DEFAULT '[]',   -- JSON
  subject       TEXT NOT NULL DEFAULT '',
  date          INTEGER NOT NULL,          -- epoch s, en-tête Date
  snippet       TEXT NOT NULL DEFAULT '',  -- ~140 caractères de texte
  size          INTEGER NOT NULL DEFAULT 0,
  is_read       INTEGER NOT NULL DEFAULT 0,
  is_flagged    INTEGER NOT NULL DEFAULT 0,  -- \Flagged = Signalé
  is_answered   INTEGER NOT NULL DEFAULT 0,
  is_draft      INTEGER NOT NULL DEFAULT 0,
  has_attachment INTEGER NOT NULL DEFAULT 0,
  category      TEXT CHECK (category IN
                  ('primary','transactions','updates','promotions')),
  smart_mailbox TEXT CHECK (smart_mailbox IN ('colis','factures')),
  category_reason TEXT,                    -- motif affiché (§5.4)
  list_unsubscribe TEXT,                   -- en-tête brut, signal de classement
  body_text     TEXT,                      -- cache, nullable
  body_html     TEXT,                      -- cache, nullable (avant assainissement)
  eml_path      TEXT,                      -- .eml brut en cache fichier
  attachment_text TEXT,                    -- texte extrait des pièces jointes (V1.1)
  body_state    TEXT NOT NULL DEFAULT 'none'
                  CHECK (body_state IN ('none','fetching','cached','error')),
  snoozed_until INTEGER,                   -- Rappeler, local uniquement (§8)
  UNIQUE (folder_id, uid)
);
CREATE INDEX idx_messages_folder_date ON messages(folder_id, date DESC);
CREATE INDEX idx_messages_account_date ON messages(account_id, date DESC);
CREATE INDEX idx_messages_thread ON messages(thread_id, date);
CREATE INDEX idx_messages_unread ON messages(account_id, is_read, date DESC);
CREATE INDEX idx_messages_category ON messages(folder_id, category, date DESC);
CREATE INDEX idx_messages_snooze ON messages(snoozed_until)
  WHERE snoozed_until IS NOT NULL;

CREATE TABLE attachments (
  id            INTEGER PRIMARY KEY,
  message_id    INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  filename      TEXT NOT NULL,
  mime_type     TEXT NOT NULL,
  size          INTEGER NOT NULL DEFAULT 0,
  imap_part     TEXT NOT NULL,             -- section BODY[2.1] etc.
  content_id    TEXT,                      -- cid: pour images inline
  is_inline     INTEGER NOT NULL DEFAULT 0,
  local_path    TEXT                       -- téléchargée à la demande
);

CREATE TABLE labels (                      -- étiquettes affichées en colonne
  id            INTEGER PRIMARY KEY,
  account_id    INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  folder_id     INTEGER REFERENCES folders(id),  -- libellé Gmail = dossier
  name          TEXT NOT NULL,             -- A CONSERVER, Commandes…
  color         TEXT NOT NULL,
  sort_order    INTEGER NOT NULL,
  UNIQUE (account_id, name)
);

CREATE TABLE message_labels (              -- pour comptes non-Gmail (mots-clés IMAP)
  message_id    INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  label_id      INTEGER NOT NULL REFERENCES labels(id) ON DELETE CASCADE,
  PRIMARY KEY (message_id, label_id)
);

CREATE TABLE sender_rules (                -- règles apprises, §5.5
  id            INTEGER PRIMARY KEY,
  match_kind    TEXT NOT NULL CHECK (match_kind IN ('address','domain')),
  pattern       TEXT NOT NULL,             -- adresse ou domaine, minuscules
  category      TEXT,                      -- catégorie forcée, nullable
  smart_mailbox TEXT,                      -- 'colis' | 'factures' | 'a_conserver'…
  created_at    INTEGER NOT NULL,
  applied_count INTEGER NOT NULL DEFAULT 0,
  UNIQUE (match_kind, pattern)
);

CREATE TABLE vip_senders (                 -- Favoris > VIP
  address       TEXT PRIMARY KEY
);

CREATE TABLE pending_actions (             -- file hors-ligne, §8.3
  id            INTEGER PRIMARY KEY,
  account_id    INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  kind          TEXT NOT NULL,   -- mark_read, mark_unread, flag, unflag,
                                 -- archive, trash, spam, not_spam, move,
                                 -- label, unlabel, send, save_draft,
                                 -- delete_forever
  message_id    INTEGER REFERENCES messages(id) ON DELETE SET NULL,
  payload       TEXT NOT NULL DEFAULT '{}',  -- JSON : dossier cible, étiquette…
  state         TEXT NOT NULL DEFAULT 'pending'
                  CHECK (state IN ('pending','applying','done','failed')),
  attempts      INTEGER NOT NULL DEFAULT 0,
  last_error    TEXT,
  created_at    INTEGER NOT NULL
);
CREATE INDEX idx_pending_account ON pending_actions(account_id, state, id);

CREATE TABLE identities (                  -- alias / envoyer en tant que (P0)
  id            INTEGER PRIMARY KEY,
  account_id    INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  address       TEXT NOT NULL,
  display_name  TEXT,
  reply_to      TEXT,
  signature_id  INTEGER,
  sent_folder_id INTEGER REFERENCES folders(id),
  drafts_folder_id INTEGER REFERENCES folders(id),
  is_default    INTEGER NOT NULL DEFAULT 0,
  UNIQUE (account_id, address)
);

CREATE TABLE rules (                       -- règles de tri locales (P0, §12.2)
  id            INTEGER PRIMARY KEY,
  name          TEXT NOT NULL,
  account_id    INTEGER REFERENCES accounts(id),  -- NULL = tous comptes
  enabled       INTEGER NOT NULL DEFAULT 1,
  sort_order    INTEGER NOT NULL,
  conditions    TEXT NOT NULL,             -- JSON, même grammaire que la recherche (§9)
  actions       TEXT NOT NULL,             -- JSON : move/label/flag/archive/trash/notify/stop…
  stop_processing INTEGER NOT NULL DEFAULT 0,
  run_on_arrival INTEGER NOT NULL DEFAULT 1,
  created_at    INTEGER NOT NULL
);

CREATE TABLE rule_runs (                   -- journal + simulation (dry-run)
  id            INTEGER PRIMARY KEY,
  rule_id       INTEGER REFERENCES rules(id) ON DELETE CASCADE,
  message_id    INTEGER REFERENCES messages(id) ON DELETE SET NULL,
  action        TEXT NOT NULL,
  simulated     INTEGER NOT NULL DEFAULT 0,
  applied_at    INTEGER NOT NULL
);

CREATE TABLE scheduled_sends (             -- envoi programmé (P0)
  id            INTEGER PRIMARY KEY,
  account_id    INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  identity_id   INTEGER REFERENCES identities(id),
  eml_path      TEXT NOT NULL,             -- message construit, en cache durable
  send_at       INTEGER NOT NULL,          -- epoch s
  state         TEXT NOT NULL DEFAULT 'scheduled'
                  CHECK (state IN ('scheduled','sending','sent','failed','cancelled')),
  last_error    TEXT
);

CREATE TABLE followups (                   -- suivi sans réponse (P0)
  id            INTEGER PRIMARY KEY,
  thread_id     INTEGER REFERENCES threads(id) ON DELETE CASCADE,
  message_id    INTEGER REFERENCES messages(id) ON DELETE CASCADE,
  remind_at     INTEGER NOT NULL,
  state         TEXT NOT NULL DEFAULT 'waiting'
                  CHECK (state IN ('waiting','answered','reminded','cancelled'))
);

CREATE TABLE thread_state (                -- épingler / silence (P0)
  thread_id     INTEGER PRIMARY KEY REFERENCES threads(id) ON DELETE CASCADE,
  pinned        INTEGER NOT NULL DEFAULT 0,
  muted         INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE contacts (                    -- local + CardDAV (P0)
  id            INTEGER PRIMARY KEY,
  display_name  TEXT,
  emails        TEXT NOT NULL DEFAULT '[]',  -- JSON
  photo_path    TEXT,
  is_vip        INTEGER NOT NULL DEFAULT 0,
  carddav_href  TEXT,                      -- NULL si contact seulement local
  carddav_etag  TEXT,
  vcard         TEXT,                      -- source de vérité CardDAV
  importance    INTEGER NOT NULL DEFAULT 0 -- classement de la complétion
);

CREATE TABLE subscriptions (               -- newsletters / désinscription (P0)
  id            INTEGER PRIMARY KEY,
  sender_addr   TEXT NOT NULL,
  sender_domain TEXT NOT NULL,
  list_unsubscribe TEXT,
  one_click     INTEGER NOT NULL DEFAULT 0,  -- RFC 8058
  message_count INTEGER NOT NULL DEFAULT 0,
  last_seen_at  INTEGER,
  state         TEXT NOT NULL DEFAULT 'active'
                  CHECK (state IN ('active','unsubscribed','blocked','allowed')),
  UNIQUE (sender_addr)
);

CREATE TABLE templates (                   -- modèles et extraits (P0/P1)
  id            INTEGER PRIMARY KEY,
  name          TEXT NOT NULL,
  kind          TEXT NOT NULL CHECK (kind IN ('template','snippet')),
  subject       TEXT,
  body          TEXT NOT NULL,
  identity_id   INTEGER REFERENCES identities(id)
);

CREATE TABLE audit_log (                   -- actions automatiques, annulables
  id            INTEGER PRIMARY KEY,
  kind          TEXT NOT NULL,             -- rule, classification, unsubscribe, retention…
  detail        TEXT NOT NULL,             -- JSON : quoi, pourquoi, motif affiché
  message_id    INTEGER REFERENCES messages(id) ON DELETE SET NULL,
  created_at    INTEGER NOT NULL,
  undone_at     INTEGER
);

CREATE VIRTUAL TABLE messages_fts USING fts5(
  subject, from_name, from_addr, body_text, attachment_text,
  content='messages', content_rowid='id',
  tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
  INSERT INTO messages_fts(rowid, subject, from_name, from_addr, body_text, attachment_text)
  VALUES (new.id, new.subject, new.from_name, new.from_addr, COALESCE(new.body_text, new.snippet), new.attachment_text);
END;
CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, subject, from_name, from_addr, body_text, attachment_text)
  VALUES ('delete', old.id, old.subject, old.from_name, old.from_addr, COALESCE(old.body_text, old.snippet), old.attachment_text);
END;
CREATE TRIGGER messages_au AFTER UPDATE OF subject, from_name, from_addr, body_text, snippet, attachment_text ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, subject, from_name, from_addr, body_text, attachment_text)
  VALUES ('delete', old.id, old.subject, old.from_name, old.from_addr, COALESCE(old.body_text, old.snippet), old.attachment_text);
  INSERT INTO messages_fts(rowid, subject, from_name, from_addr, body_text, attachment_text)
  VALUES (new.id, new.subject, new.from_name, new.from_addr, COALESCE(new.body_text, new.snippet), new.attachment_text);
END;

-- Identifiants cités par chaque message (le sien compris) : deux messages qui
-- partagent un identifiant sont dans le même fil, quel que soit l'ordre d'arrivée.
CREATE TABLE message_refs (
  message_id    INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  ref           TEXT NOT NULL,
  position      INTEGER NOT NULL,
  PRIMARY KEY (message_id, ref)
) WITHOUT ROWID;
CREATE INDEX idx_message_refs_ref ON message_refs(ref);
CREATE INDEX idx_messages_header_id ON messages(message_id);
CREATE INDEX idx_messages_gmail ON messages(account_id, gmail_msgid) WHERE gmail_msgid IS NOT NULL;
CREATE INDEX idx_messages_smart ON messages(smart_mailbox, date DESC) WHERE smart_mailbox IS NOT NULL;

-- Adresses à qui l'utilisateur a déjà écrit : « expéditeur connu » et complétion.
CREATE TABLE known_addresses (
  address       TEXT PRIMARY KEY,
  name          TEXT,
  sent_count    INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE settings (
  key           TEXT PRIMARY KEY,
  value         TEXT NOT NULL
);
