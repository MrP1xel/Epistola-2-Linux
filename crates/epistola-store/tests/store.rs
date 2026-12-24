use epistola_core::mime::Headers;
use epistola_core::*;
use epistola_store::*;

fn account(s: &mut Store, name: &str, gmail: bool) -> AccountId {
    s.add_account(&NewAccount {
        address: format!("moi@{name}.test"),
        display_name: None,
        short_label: name.into(),
        imap: ("localhost".into(), 143, Security::Plain),
        smtp: ("localhost".into(), 25, Security::Plain),
        login: "moi".into(),
        auth_kind: AuthKind::Password,
        is_gmail: gmail,
        secret_ref: None,
    })
    .unwrap()
}

fn setup() -> (Store, AccountId, FolderId) {
    let mut s = Store::open_in_memory().unwrap();
    let a = account(&mut s, "un", false);
    let inbox = s.upsert_folder(a, "INBOX", "INBOX", Some(FolderRole::Inbox)).unwrap();
    (s, a, inbox)
}

fn msg(folder: FolderId, uid: u32, from: &str, subject: &str) -> NewMessage {
    NewMessage {
        folder_id: folder,
        uid: Some(uid),
        headers: Headers {
            message_id: Some(format!("{folder}.{uid}@x")),
            from: Address::new(None, from),
            subject: subject.into(),
            date: Some(1_700_000_000 + uid as i64),
            ..Default::default()
        },
        received: 1_700_000_000 + uid as i64,
        ..Default::default()
    }
}

fn query(view: View) -> ListQuery {
    ListQuery { account: None, view, category: None, search: String::new(), limit: 100, sort: Default::default(), only: Default::default() }
}

fn search(s: &Store, q: &str) -> Vec<String> {
    let q = ListQuery { search: q.into(), ..query(View::Inbox) };
    s.list(&q).unwrap().into_iter().map(|r| r.subject).collect()
}

#[test]
fn archive_then_undo_before_sync_leaves_no_trace() {
    let (mut s, a, inbox) = setup();
    let id = s.ingest(a, inbox, &[msg(inbox, 7, "claire@x.test", "Bonjour")]).unwrap()[0];
    let undo = s.apply(&[id], &Action::Move(Target::Archive)).unwrap();
    assert!(s.list(&query(View::Inbox)).unwrap().is_empty());
    // Une synchro pendant l'attente ne doit pas ramener le message.
    assert!(s.ingest(a, inbox, &[msg(inbox, 7, "claire@x.test", "Bonjour")]).unwrap().is_empty());
    s.undo(&undo).unwrap();
    assert_eq!(s.location(id).unwrap(), (a, inbox, Some(7), Some(format!("{inbox}.7@x"))));
    assert_eq!(s.next_pending(a).unwrap(), None);
}

#[test]
fn undo_after_sync_queues_the_inverse() {
    let (mut s, a, inbox) = setup();
    let id = s.ingest(a, inbox, &[msg(inbox, 7, "claire@x.test", "Bonjour")]).unwrap()[0];
    let undo = s.apply(&[id], &Action::Move(Target::Trash)).unwrap();
    let p = s.next_pending(a).unwrap().unwrap();
    s.pending_done(&p).unwrap();
    let trash = s.folder_by_role(a, FolderRole::Trash).unwrap().unwrap().id;
    // Le serveur annonce le message dans la corbeille : pas de doublon.
    let mut there = msg(trash, 3, "claire@x.test", "Bonjour");
    there.headers.message_id = Some(format!("{inbox}.7@x"));
    assert!(s.ingest(a, trash, &[there]).unwrap().is_empty());
    s.undo(&undo).unwrap();
    let p = s.next_pending(a).unwrap().unwrap();
    assert!(matches!(p.kind, PendingKind::Move { at, to } if at.folder == trash && at.uid == Some(3) && to == inbox));
    assert_eq!(s.list(&query(View::Inbox)).unwrap().len(), 1);
}

#[test]
fn refused_action_is_reverted_and_kept_visible() {
    let (mut s, a, inbox) = setup();
    let id = s.ingest(a, inbox, &[msg(inbox, 7, "claire@x.test", "Bonjour")]).unwrap()[0];
    s.apply(&[id], &Action::Move(Target::Archive)).unwrap();
    let p = s.next_pending(a).unwrap().unwrap();
    s.pending_failed(&p, "quota").unwrap();
    assert_eq!(s.list(&query(View::Inbox)).unwrap().len(), 1);
    assert_eq!(s.failed_actions().unwrap()[0].2, "quota");
}

#[test]
fn interrupted_send_is_never_replayed() {
    let (mut s, a, _) = setup();
    let send = |t| PendingKind::Send { eml_path: "x".into(), from: "a".into(), recipients: vec![], not_before: t, draft_id: None };
    s.enqueue(a, None, &send(now() + 60)).unwrap();
    assert_eq!(s.next_pending(a).unwrap(), None, "envoi différé");
    s.enqueue(a, None, &send(0)).unwrap();
    assert!(s.next_pending(a).unwrap().is_some());
    assert_eq!(s.recover_pending().unwrap(), 1);
    assert_eq!(s.next_pending(a).unwrap(), None);
    assert_eq!(s.failed_actions().unwrap().len(), 1);
}

#[test]
fn permanent_deletion_only_from_trash() {
    let (mut s, a, inbox) = setup();
    let id = s.ingest(a, inbox, &[msg(inbox, 7, "claire@x.test", "Bonjour")]).unwrap()[0];
    assert!(s.apply(&[id], &Action::DeleteForever).is_err());
    assert_eq!(s.list(&query(View::Inbox)).unwrap().len(), 1);
}

#[test]
fn threads_join_whatever_the_order() {
    let (mut s, a, inbox) = setup();
    let mut m = [msg(inbox, 1, "a@x.test", "Sujet"), msg(inbox, 2, "b@x.test", "Re: Sujet"), msg(inbox, 3, "a@x.test", "Re: Sujet")];
    m[1].headers.references = vec![format!("{inbox}.1@x")];
    m[2].headers.references = vec![format!("{inbox}.2@x")];
    // Du plus récent au plus ancien, le chaînon central en dernier.
    let order = [m[2].clone(), m[0].clone(), m[1].clone()];
    s.ingest(a, inbox, &order).unwrap();
    let rows = s.list(&query(View::Inbox)).unwrap();
    assert!(rows.iter().all(|r| r.thread_count == 3), "{rows:?}");
    let last = s.message(rows[0].id).unwrap();
    assert_eq!(s.thread(&last).unwrap().len(), 2);
}

#[test]
fn gmail_copies_are_shown_once_and_share_flags() {
    let mut s = Store::open_in_memory().unwrap();
    let a = account(&mut s, "gmail", true);
    let inbox = s.upsert_folder(a, "INBOX", "INBOX", Some(FolderRole::Inbox)).unwrap();
    let keep = s.upsert_folder(a, "A CONSERVER", "A CONSERVER", None).unwrap();
    s.upsert_folder(a, "[Gmail]/All Mail", "Tous", Some(FolderRole::All)).unwrap();
    s.upsert_label(a, "A CONSERVER", Some(keep)).unwrap();
    for f in [keep, inbox] {
        let mut m = msg(f, 1, "x@y.test", "Note importante");
        m.gmail_msgid = Some(99);
        s.ingest(a, f, &[m]).unwrap();
    }
    assert_eq!(search(&s, "importante").len(), 1);
    let id = s.list(&query(View::Inbox)).unwrap()[0].id;
    assert_eq!(s.message(id).unwrap().labels, ["A CONSERVER"]);
    s.apply(&[id], &Action::SetRead(true)).unwrap();
    assert_eq!(s.count(None, &View::ToKeep, true).unwrap(), 0);
    s.apply(&[id], &Action::Move(Target::Archive)).unwrap();
    assert_eq!(s.count(None, &View::ToKeep, false).unwrap(), 1);
    assert_eq!(s.count(None, &View::Inbox, false).unwrap(), 0);
}

#[test]
fn search_operators() {
    let (mut s, a, inbox) = setup();
    let mut facture = msg(inbox, 1, "compta@x.test", "Facture d'été");
    facture.size = 2 << 20;
    facture.attachment_names = vec!["f.pdf".into()];
    let ticket = msg(inbox, 2, "promo@y.test", "Ticket");
    s.ingest(a, inbox, &[facture, ticket, msg(inbox, 3, "claire@z.test", "Réunion")]).unwrap();
    assert_eq!(search(&s, "(facture OR ticket) larger:1MB -from:promo"), ["Facture d'été"]);
    assert_eq!(search(&s, "reun"), ["Réunion"]);
    assert_eq!(search(&s, "has:attachment"), ["Facture d'été"]);
    assert_eq!(search(&s, "from:claire@z.test is:unread in:inbox account:un"), ["Réunion"]);
    assert_eq!(search(&s, "-reunion").len(), 2);
    for hostile in ["\"", "AND", "* ^", "a\"b OR", "NEAR(", "from:\"", "{x}:y", "'; DROP TABLE messages"] {
        search(&s, hostile);
    }
}

#[test]
fn body_becomes_searchable_and_reclassifies() {
    let (mut s, a, inbox) = setup();
    let id = s.ingest(a, inbox, &[msg(inbox, 1, "noreply@shop.test", "Bonjour")]).unwrap()[0];
    assert_eq!(s.message(id).unwrap().row.category, Some(Category::Updates));
    s.save_body(id, &BodyUpdate { text: Some("Voici votre numéro de suivi : XY42".into()), ..Default::default() }).unwrap();
    assert_eq!(search(&s, "XY42").len(), 1);
    assert_eq!(s.count(None, &View::Parcels, false).unwrap(), 1);
}

#[test]
fn learned_rules_are_explicit_and_reversible() {
    let (mut s, a, inbox) = setup();
    let id = s.ingest(a, inbox, &[msg(inbox, 1, "Claire@x.test", "Bonjour")]).unwrap()[0];
    s.learn_sender("claire@x.test", Category::Updates, None).unwrap();
    assert_eq!(s.message(id).unwrap().row.reason.as_deref(), Some("Règle apprise : claire@x.test"));
    assert_eq!(s.learned_rules().unwrap()[0].2, 1);
    s.forget_rule("claire@x.test").unwrap();
    assert_eq!(s.message(id).unwrap().row.category, Some(Category::Primary));
    s.classify_manually(id, Category::Promotions, None).unwrap();
    s.save_body(id, &BodyUpdate::default()).unwrap();
    assert_eq!(s.message(id).unwrap().row.category, Some(Category::Promotions));
}

#[test]
fn snooze_hides_until_due() {
    let (mut s, a, inbox) = setup();
    let id = s.ingest(a, inbox, &[msg(inbox, 1, "claire@x.test", "Bonjour")]).unwrap()[0];
    s.apply(&[id], &Action::SetRead(true)).unwrap();
    s.apply(&[id], &Action::Snooze(Some(now() + 60))).unwrap();
    assert_eq!(s.count(None, &View::Inbox, false).unwrap(), 0);
    assert_eq!(s.count(None, &View::Reminders, false).unwrap(), 1);
    s.apply(&[id], &Action::Snooze(Some(now() - 1))).unwrap();
    assert_eq!(s.wake_reminders().unwrap(), [id]);
    assert_eq!(s.count(None, &View::Inbox, true).unwrap(), 1);
}

#[test]
fn server_flags_do_not_override_a_waiting_action() {
    let (mut s, a, inbox) = setup();
    let id = s.ingest(a, inbox, &[msg(inbox, 1, "claire@x.test", "Bonjour")]).unwrap()[0];
    s.apply(&[id], &Action::SetRead(true)).unwrap();
    let server = [FlagUpdate { uid: 1, is_read: false, is_flagged: false, is_answered: false, labels: vec![] }];
    assert!(!s.update_flags(inbox, &server).unwrap());
    let p = s.next_pending(a).unwrap().unwrap();
    s.pending_done(&p).unwrap();
    assert!(s.update_flags(inbox, &server).unwrap());
    assert!(!s.message(id).unwrap().row.is_read);
}

#[test]
fn deleting_an_account_removes_everything() {
    let (mut s, a, inbox) = setup();
    s.upsert_label(a, "X", Some(inbox)).unwrap();
    let id = s.ingest(a, inbox, &[msg(inbox, 1, "claire@x.test", "Bonjour")]).unwrap()[0];
    s.apply(&[id], &Action::SetFlagged(true)).unwrap();
    s.delete_account(a).unwrap();
    assert!(search(&s, "bonjour").is_empty());
}

#[test]
fn every_mail_of_a_parcel_follows_it() {
    let (mut s, a, inbox) = setup();
    let mail = |uid, subject: &str, ago: i64| NewMessage {
        headers: Headers { date: Some(now() - ago), ..msg(inbox, uid, "shipment-tracking@amazon.fr", subject).headers },
        received: now() - ago,
        snippet: "N° de commande 404-1234567-7654321".into(),
        ..msg(inbox, uid, "", "")
    };
    s.ingest(a, inbox, &[mail(1, "Expédié : « Lampe »", 90_000), msg(inbox, 2, "claire@x.test", "Bonjour")]).unwrap();
    let shown = |s: &Store| -> Vec<Option<String>> { s.list(&query(View::Parcels)).unwrap().into_iter().map(|r| r.parcel.map(|p| p.text)).collect() };
    assert_eq!(shown(&s), [Some("Colis expédié".into())]);

    // Le corps, arrivé plus tard, donne la date.
    let id = s.list(&query(View::Parcels)).unwrap()[0].id;
    s.save_body(id, &BodyUpdate { html: Some("<p>Nouvelle date : <b>après-demain</b></p>".into()), ..Default::default() }).unwrap();
    assert_eq!(shown(&s), [Some("Colis expédié · Livraison demain".into())]);

    s.ingest(a, inbox, &[mail(3, "Livré : « Lampe »", 60)]).unwrap();
    assert_eq!(shown(&s), [Some("Colis livré".into()), Some("Colis livré".into())]);
    assert!(s.list(&query(View::Inbox)).unwrap().iter().any(|r| r.subject == "Bonjour" && r.parcel.is_none()));
}

#[test]
fn accounts_are_customized_and_forgotten() {
    let (mut s, a, _) = setup();
    let mut account = s.account(a).unwrap();
    account.short_label = "Maison".into();
    account.avatar = Some("icon:home".into());
    s.customize_account(&account).unwrap();
    assert_eq!(s.account(a).unwrap(), account);

    assert_eq!(s.favourites(Some(a)).unwrap(), None);
    s.set_favourites(Some(a), &["sent".into(), "label:Vacances".into()]).unwrap();
    assert_eq!(s.favourites(Some(a)).unwrap().unwrap(), ["sent", "label:Vacances"]);
    assert_eq!(s.favourites(None).unwrap().unwrap(), ["sent", "label:Vacances"], "les mêmes pour tous, sauf demande");
    s.set_setting("favourites_by_account", "1").unwrap();
    s.set_favourites(Some(a), &["trash".into()]).unwrap();
    assert_eq!(s.favourites(Some(a)).unwrap().unwrap(), ["trash"]);
    assert_eq!(s.favourites(None).unwrap().unwrap(), ["sent", "label:Vacances"]);

    let (pro, perso) = (s.add_signature("Pro", "Moi\nAtelier").unwrap(), s.add_signature("Perso", "Bises").unwrap());
    let name = |s: &Store| s.default_signature(a).unwrap().map(|x| x.name);
    assert_eq!(name(&s), None);
    s.set_setting("signature", &pro.to_string()).unwrap();
    assert_eq!(name(&s).as_deref(), Some("Pro"));
    s.set_setting(&format!("signature:{a}"), &perso.to_string()).unwrap();
    assert_eq!(name(&s).as_deref(), Some("Perso"));
    s.set_setting(&format!("signature:{a}"), "none").unwrap();
    assert_eq!(name(&s), None);
    s.set_setting(&format!("signature:{a}"), &perso.to_string()).unwrap();
    s.delete_signature(perso).unwrap();
    assert_eq!(name(&s).as_deref(), Some("Pro"));

    s.delete_account(a).unwrap();
    assert_ne!(s.favourites(Some(a)).unwrap().unwrap_or_default(), ["trash"]);
}

#[test]
fn labels_are_ordered_hidden_and_renamed() {
    let (mut s, a, inbox) = setup();
    let id = s.ingest(a, inbox, &[msg(inbox, 7, "claire@x.test", "Bonjour")]).unwrap()[0];
    for name in ["Un", "Deux", "Trois"] {
        s.upsert_label(a, name, None).unwrap();
    }
    let names = |s: &Store| s.label_names(None).unwrap().into_iter().filter(|n| ["Un", "Deux", "Trois", "Trio"].contains(&n.as_str())).collect::<Vec<_>>();
    s.move_label("Trois", true).unwrap();
    assert_eq!(names(&s), ["Un", "Trois", "Deux"]);
    s.hide_label("Trois", true).unwrap();
    assert!(!s.counts(None).unwrap().labels.iter().any(|l| l.0 == "Trois"));
    s.apply(&[id], &Action::Label { name: "Trois".into(), add: true }).unwrap();
    s.rename_label(a, "Trois", "Trio").unwrap();
    assert!(s.message(id).unwrap().labels.contains(&"Trio".to_owned()));
    assert_eq!(s.hidden_labels().unwrap(), ["Trio"]);
    s.delete_label(a, "Trio").unwrap();
    assert!(!s.message(id).unwrap().labels.contains(&"Trio".to_owned()));
    assert_eq!(names(&s), ["Un", "Deux"]);

    s.save_search("Factures de Claire", Some("from:claire")).unwrap();
    s.save_search("Factures de Claire", Some("from:claire is:unread")).unwrap();
    assert_eq!(s.searches().unwrap(), [("Factures de Claire".to_owned(), "from:claire is:unread".to_owned())]);
    s.save_search("Factures de Claire", None).unwrap();
    assert!(s.searches().unwrap().is_empty());
}
