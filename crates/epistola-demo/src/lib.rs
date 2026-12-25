//! Boîtes de démonstration : les messages fictifs des maquettes, sans réseau.

use base64::prelude::*;
use epistola_core::*;
use epistola_store::{Verdict, BodyUpdate, NewAccount, NewMessage, Store, now};

struct Mail<'a> {
    account: usize,
    /// Minutes avant maintenant.
    ago: i64,
    from: (&'a str, &'a str),
    subject: &'a str,
    body: &'a str,
    unread: bool,
    flagged: bool,
    list: bool,
    label: Option<&'a str>,
}

const BASE: Mail = Mail { account: 0, ago: 0, from: ("", ""), subject: "", body: "", unread: false, flagged: false, list: false, label: None };

const INVITATION: &str = "From: Claire Fontaine <claire@exemple.test>\r\nTo: moi@gmail.test\r\nSubject: =?utf-8?Q?R=C3=A9union_de_janvier?=\r\n\
Message-ID: <reunion-3@demo>\r\nReferences: <reunion-1@demo> <reunion-2@demo>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n\
--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nParfait, à 14 h alors !\r\n\r\nJe t'envoie l'ordre du jour ce soir, avec le compte rendu de la dernière fois.\r\n\
Si tu peux jeter un œil au budget avant, on gagnera du temps.\r\n\r\nÀ demain,\r\nClaire\r\n\
--b\r\nContent-Type: application/pdf; name=ordre-du-jour.pdf\r\nContent-Disposition: attachment; filename=ordre-du-jour.pdf\r\n\r\n%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 420 300]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>>>endobj\n4 0 obj<</Length 106>>stream\nBT /F 24 Tf 40 230 Td (Ordre du jour) Tj /F 14 Tf 0 -40 Td (1. Budget) Tj 0 -24 Td (2. Calendrier) Tj ET\nendstream endobj\n5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\r\n\
--b\r\nContent-Type: application/vnd.openxmlformats-officedocument.spreadsheetml.sheet; name=budget-2027.xlsx\r\nContent-Disposition: attachment; filename=budget-2027.xlsx\r\n\r\ndemo\r\n\
--b\r\nContent-Type: text/calendar; charset=utf-8; method=REQUEST\r\n\r\nBEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Réunion de janvier\r\nDTSTART:@START@\r\nDTEND:@END@\r\n\
ORGANIZER:mailto:claire@exemple.test\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n--b--\r\n";

const PROMO_HTML: &str = "<h2>Les offres du jour</h2><p>Sélection du jour : stockage, audio et maison connectée, dès 9 h.</p>\
<p><img src=\"https://images.exemple.test/pixel.gif\" width=\"200\" height=\"80\" alt=\"bannière\"></p><p><a href=\"https://exemple.test/offres\">Voir les offres</a></p>\
<script>document.body.innerHTML='script exécuté'</script>";

/// Catalogue de fuites fictif, au format de Have I Been Pwned.
pub const BREACHES: &str = r#"[
{"Name":"BonsPlans","Title":"Bons Plans","Domain":"bonsplans.test","BreachDate":"2025-03-14","PwnCount":2450000,"DataClasses":["Email addresses","Names","Passwords","Phone numbers"],"IsVerified":true},
{"Name":"BonsPlans2019","Title":"Bons Plans","Domain":"bonsplans.test","BreachDate":"2019-06-02","PwnCount":310000,"DataClasses":["Email addresses","Passwords"],"IsVerified":true}
]"#;

pub fn fill(store: &mut Store, dir: &std::path::Path) -> epistola_store::Result<()> {
    let mut accounts = Vec::new();
    let personal = store.add_signature("Personnelle", "Camille")?;
    store.add_signature("Travail", "**Camille Martin**\nAtelier Demo\n01 23 45 67 89")?;
    store.set_setting("signature", &personal.to_string())?;
    for (label, gmail, avatar) in [("gmail", true, "icon:home"), ("perso", false, "image:montagne"), ("pro", false, "icon:work")] {
        let host = || ("localhost".to_owned(), 143, Security::Plain);
        let id = store.add_account(&NewAccount {
            address: format!("moi@{label}.test"),
            display_name: Some("Camille".into()),
            short_label: label.into(),
            imap: host(),
            smtp: host(),
            login: "moi".into(),
            auth_kind: AuthKind::Password,
            is_gmail: gmail,
            secret_ref: None,
        })?;
        let account = store.account(id)?;
        store.customize_account(&epistola_core::Account { avatar: Some(avatar.into()), ..account })?;
        for (path, name, role) in [
            ("INBOX", "INBOX", FolderRole::Inbox), ("Sent", "Envoyés", FolderRole::Sent), ("Drafts", "Brouillons", FolderRole::Drafts),
            ("Trash", "Corbeille", FolderRole::Trash), ("Junk", "Pourriel", FolderRole::Spam),
            if gmail { ("[Gmail]/All Mail", "Tous les messages", FolderRole::All) } else { ("Archive", "Archive", FolderRole::Archive) },
        ] {
            store.upsert_folder(id, path, name, Some(role))?;
        }
        accounts.push(id);
    }
    for name in [LABEL_KEEP, "Commandes", "Fitness Club", "Investissement"] {
        store.upsert_label(accounts[0], name, None)?;
    }
    store.set_vip("bonjour@fitness.test", true)?;

    let mails = [
        Mail { ago: 5, from: ("Claire Fontaine", "claire@exemple.test"), subject: "Réunion de janvier", unread: true, flagged: true, ..BASE },
        Mail { ago: 58, from: ("Amazon.fr", "shipment-tracking@amazon.fr"), subject: "En cours de livraison : « Lampe de bureau »", body: "Votre colis est en cours de livraison. Arrivée aujourd'hui. N° de commande 404-1234567-7654321", unread: true, list: true, label: Some("Commandes"), ..BASE },
        Mail { ago: 82, from: ("Fitness Club", "bonjour@fitness.test"), subject: "Randonnée de dimanche", body: "Inscriptions ouvertes : 14 km, départ 9 h devant la gare, retour prévu vers midi. Pensez aux chaussures de marche.", label: Some("Fitness Club"), ..BASE },
        Mail { account: 1, ago: 1500, from: ("Comptabilité", "compta@fournisseur.test"), subject: "Facture n° 2026-114", body: "Veuillez trouver la facture en pièce jointe. Échéance le 31 décembre, merci de confirmer la réception de ce message.", unread: true, ..BASE },
        Mail { account: 2, ago: 1560, from: ("Hébergeur", "noreply@hebergeur.test"), subject: "Renouvellement de votre domaine", body: "Votre domaine exemple.test a été renouvelé pour un an, jusqu'en 2027.", ..BASE },
        Mail { ago: 1540, from: ("Amazon.fr", "shipment-tracking@amazon.fr"), subject: "Expédié : « Lampe de bureau »", body: "Arrivée demain. N° de commande 404-1234567-7654321", list: true, ..BASE },
        Mail { account: 2, ago: 1580, from: ("Colissimo", "noreply@colissimo.fr"), subject: "Votre colis 6A00000000001 a été livré", body: "Votre colis a été remis au destinataire.", list: true, ..BASE },
        Mail { ago: 1600, from: ("Bons Plans", "news@bonsplans.test"), subject: "Les offres du jour", body: "Sélection du jour : stockage, audio et maison connectée, dès 9 h…", list: true, ..BASE },
        Mail { account: 1, ago: 1700, from: ("Paul Durand", "paul@exemple.test"), subject: "Photos du week-end", body: "Salut,\n\nJe t'ai mis les photos dans le dossier partagé, et la vidéo est là : https://youtu.be/aqz-KE-bpKQ\n\nOn était ici : https://www.google.com/maps/place/Annecy\n\nIl y en a une très bien de toute la famille devant le lac.\n\nPaul", unread: true, ..BASE },
        Mail { account: 1, ago: 1900, from: ("Paul Durand", "paul@exemple.test"), subject: "Le trajet", body: "https://maps.app.goo.gl/AbCdEf123 https://www.youtube.com/watch?v=aqz-KE-bpKQ [image: carte.png]", ..BASE },
        Mail { ago: 4400, from: ("Supermarché", "tickets@magasin.test"), subject: "Votre ticket de caisse", body: "Merci de votre visite. Voici votre ticket de caisse du jour.", label: Some(LABEL_KEEP), ..BASE },
        Mail { account: 2, ago: 5900, from: ("Lina Moreau", "lina@exemple.test"), subject: "Devis pour le site", body: "Bonjour,\n\nPeux-tu me dire si le devis te convient ? J'aimerais commencer début janvier.\n\nMerci,\nLina", ..BASE },
    ];
    let start = now() / 60 * 60;
    for (i, m) in mails.iter().enumerate() {
        let account = accounts[m.account];
        let inbox = store.role_folder(account, FolderRole::Inbox)?;
        let mut raw = None;
        let mut parsed = mime::Parsed { text: Some(m.body.into()), ..Default::default() };
        if i == 0 {
            let stamp = |hour| (chrono::Local::now() + chrono::Duration::days(1)).format(&format!("%Y%m%dT{hour}0000")).to_string();
            let eml = INVITATION.replace("@START@", &stamp(14)).replace("@END@", &stamp(15));
            parsed = mime::parse(eml.as_bytes()).unwrap_or_default();
            raw = Some(eml);
        } else if m.subject == "Photos du week-end" {
            let photo = |name: &str, data: &[u8]| {
                format!("--b\r\nContent-Type: image/png; name={name}\r\nContent-Disposition: attachment; filename={name}\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n", BASE64_STANDARD.encode(data))
            };
            let eml = format!(
                "From: Paul Durand <paul@exemple.test>\r\nSubject: Photos\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{}\r\n{}{}--b--\r\n",
                m.body.replace('\n', "\r\n"),
                photo("lac.png", include_bytes!("../../../data/avatars/montagne.png")),
                photo("plage.png", include_bytes!("../../../data/avatars/mer.png")),
            );
            parsed = mime::parse(eml.as_bytes()).unwrap_or_default();
            raw = Some(eml);
        } else if m.subject == "Les offres du jour" {
            parsed.html = Some(PROMO_HTML.into());
        }
        let headers = mime::Headers {
            message_id: Some(if i == 0 { "reunion-3@demo".into() } else { format!("{i}@demo") }),
            references: if i == 0 { vec!["reunion-1@demo".into(), "reunion-2@demo".into()] } else { vec![] },
            from: Address::new(Some(m.from.0), m.from.1),
            to: vec![Address::new(Some("Camille"), &store.account(account)?.address)],
            subject: m.subject.into(),
            date: Some(start - m.ago * 60),
            list_unsubscribe: m.list.then(|| "<mailto:stop@exemple.test>".into()),
            ..Default::default()
        };
        let text = parsed.text.clone().unwrap_or_default();
        let new = NewMessage {
            folder_id: inbox, uid: Some(i as u32 + 1), headers, received: start - m.ago * 60, snippet: text::snippet(&text, 160), size: text.len() as i64,
            is_read: !m.unread, is_flagged: m.flagged, labels: m.label.map(String::from).into_iter().collect(),
            attachment_names: if m.subject.starts_with("Facture") { vec!["facture-2026-114.pdf".into()] } else if m.subject.starts_with("Photos") { vec!["lac.png".into(), "plage.png".into()] } else { vec![] },
            ..Default::default()
        };
        let id = store.ingest(account, inbox, &[new])?[0];
        let eml_path = match raw {
            Some(eml) => {
                let p = dir.join(format!("demo-{i}.eml"));
                std::fs::write(&p, eml)?;
                Some(p.to_string_lossy().into_owned())
            }
            None => None,
        };
        let mut attachments = parsed.attachments;
        if m.subject.starts_with("Facture") {
            attachments.push(Attachment { filename: "facture-2026-114.pdf".into(), mime_type: "application/pdf".into(), size: 88_000, part: usize::MAX, ..Default::default() });
        }
        let parts: Vec<usize> = attachments.iter().map(|a| a.part).collect();
        store.save_body(id, &BodyUpdate { text: parsed.text, html: parsed.html, eml_path, attachments, authenticated: None })?;
        for part in parts {
            store.set_fingerprint(id, part, "demo-sain", &[])?;
        }
    }

    // Le début du fil, et de quoi remplir les autres dossiers.
    let sent = store.role_folder(accounts[0], FolderRole::Sent)?;
    let archive = store.role_folder(accounts[0], FolderRole::All)?;
    let me = Address::new(Some("Camille"), "moi@gmail.test");
    let claire = Address::new(Some("Claire Fontaine"), "claire@exemple.test");
    for (folder, uid, mid, from, to, ago, body) in [
        (archive, 1, "reunion-1@demo", &claire, &me, 2900, "On se cale une réunion en janvier ? Quelles sont tes disponibilités ?"),
        (sent, 1, "reunion-2@demo", &me, &claire, 1010, "Je te propose jeudi 14 h ou vendredi 10 h, comme tu préfères."),
    ] {
        let headers = mime::Headers { message_id: Some(mid.into()), references: vec!["reunion-1@demo".into()], from: from.clone(), to: vec![to.clone()], subject: "Réunion de janvier".into(), date: Some(start - ago * 60), ..Default::default() };
        let new = NewMessage { folder_id: folder, uid: Some(uid), headers, received: start - ago * 60, snippet: body.into(), is_read: true, ..Default::default() };
        let id = store.ingest(accounts[0], folder, &[new])?[0];
        store.save_body(id, &BodyUpdate { text: Some(body.into()), ..Default::default() })?;
    }
    let spam = store.role_folder(accounts[0], FolderRole::Spam)?;
    let headers = mime::Headers { message_id: Some("spam@demo".into()), from: Address::new(Some("Votre Banque"), "alerte@banque-securite.test"), subject: "Votre compte sera bloqué".into(), date: Some(start - 9000), ..Default::default() };
    let id = store.ingest(accounts[0], spam, &[NewMessage { folder_id: spam, uid: Some(1), headers, received: start - 9000, ..Default::default() }])?[0];
    let trap = Attachment { filename: "releve.pdf.exe".into(), mime_type: "application/octet-stream".into(), size: 412_000, part: 1, ..Default::default() };
    store.save_body(id, &BodyUpdate { text: Some("Cliquez vite ici pour confirmer vos identifiants.".into()), attachments: vec![trap], ..Default::default() })?;
    store.set_fingerprint(id, 1, "demo-piege", &danger::inspect("releve.pdf.exe", b""))?;
    store.set_scan("demo-sain", &Verdict::Clean, 1)?;
    store.set_scan("demo-piege", &Verdict::Infected("Win.Trojan.Exemple".into()), 1)?;
    epistola_sync::save_draft(
        store,
        dir,
        accounts[0],
        &compose::Draft { to: vec![claire], subject: "Budget 2027".into(), body: "Bonjour Claire,\n\nVoici mes remarques sur le budget :\n\n- ".into(), ..Default::default() },
        None,
    )
    .map_err(|e| epistola_store::Error::Invalid(e.to_string()))?;
    Ok(())
}
