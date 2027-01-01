//! The legal pages of a server: who runs it, what it stores and the terms of use. In the
//! language of the visitor, and only when the owner has said who runs it. What they say of the
//! data is what the code of `crates/connect` does: change both together, in both languages.

use super::page::Page;
use super::use_connect;
use crate::connection::Standalone;
use leptos::prelude::*;
use rustycrew_connect_api::Legal;
use rustycrew_i18n::{common, lang, t, tf};

/// Links to the three pages, when the server has them. They open beside the form that is
/// being filled in.
#[component]
pub fn LegalLinks() -> impl IntoView {
    let public = use_connect().public;
    let shown = Memo::new(move |_| public.with(|public| public.legal.is_some()));
    view! {
        <Show when=move || shown.get()>
            <nav class="legal-links" aria-label={t!("Legal information", "Informations légales")} lang=lang().tag()>
                {[Page::Notice, Page::Privacy, Page::Terms].map(|page| view! {
                    <a href=page.path() target="_blank" rel="noopener">{page.title()}</a>
                })}
            </nav>
        </Show>
    }
}

#[component]
pub fn LegalPage(page: Page) -> impl IntoView {
    let public = use_connect().public;
    let legal = Memo::new(move |_| public.with(|public| public.legal.clone()));
    view! {
        <Standalone title=page.title().to_owned()>
            <article class="legal" lang=lang().tag()>
                {move || match legal.get() {
                    None => view! {
                        <p>{t!("The person in charge of this server has not published any legal information.","Le responsable de ce serveur n’a pas publié d’informations légales.")}</p>
                    }.into_any(),
                    Some(legal) => match page {
                        Page::Privacy => view! { <Privacy legal/> }.into_any(),
                        Page::Terms => view! { <Terms legal/> }.into_any(),
                        _ => view! { <Notice legal/> }.into_any(),
                    },
                }}
                <p><a class="connect-link" href="/">{common::BACK.get()}</a></p>
            </article>
        </Standalone>
    }
}

/// Text of the owner, shown as text and with its line breaks.
fn written(text: &str) -> impl IntoView + use<> {
    let text = if text.is_empty() {
        t!("Not given.", "Non renseigné.").to_owned()
    } else {
        text.to_owned()
    };
    view! { <p class="legal-written">{text}</p> }
}

#[component]
fn Notice(legal: Legal) -> impl IntoView {
    view! {
        <h2>{t!("Publisher of the service", "Éditeur du service")}</h2>
        {written(&legal.publisher)}
        <h2>{t!("Contact", "Contact")}</h2>
        {written(&legal.contact)}
        <h2>{t!("Host", "Hébergeur")}</h2>
        {written(&legal.host)}
        <h2>{t!("Software", "Logiciel")}</h2>
        <p>{t!("This service runs on RustyCrew Connect, which is free software.", "Ce service fonctionne avec RustyCrew Connect, un logiciel libre.")}</p>
    }
}

fn logs_kept(days: Option<u32>) -> String {
    match days {
        Some(1) => t!("They are kept for 1 day.", "Ils sont conservés 1 jour.").to_owned(),
        Some(days) => tf!(
            "They are kept for {days} days.",
            "Ils sont conservés {days} jours."
        ),
        None => t!(
            "How long they are kept depends on where the server is hosted; the software does not \
             write them to a file itself.",
            "Leur durée de conservation dépend de l’hébergement du serveur ; le logiciel ne les \
             enregistre pas lui-même dans un fichier."
        )
        .to_owned(),
    }
}

#[component]
fn Privacy(legal: Legal) -> impl IntoView {
    view! {
        <p>{t!("This page describes the data that this server records, why, and for how long.", "Cette page décrit les données que ce serveur enregistre, pourquoi et combien de temps.")}</p>

        <h2>{t!("Data controller", "Responsable du traitement")}</h2>
        {written(&legal.publisher)}
        {written(&legal.contact)}

        <h2>{t!("What the server records", "Ce que le serveur enregistre")}</h2>
        <ul>
            <li>{t!("Your account: the name you chose, a hash of the password (Argon2id, the password itself is not kept), the date it was created, the date it was last used and, where it applies, its deactivation. Kept until the account is deleted.", "Votre compte : le nom choisi, une empreinte du mot de passe (Argon2id, le mot de passe lui-même n’est pas gardé), la date de création, la date de dernière utilisation et, le cas échéant, la désactivation. Gardé jusqu’à la suppression du compte.")}</li>
            <li>{t!("Your machines: their name, the version of RustyCrew, their public key, a hash of their token, the date they were added and last connected. Kept until the machine is removed or the account is deleted.", "Vos machines : leur nom, la version de RustyCrew, leur clé publique, une empreinte de leur jeton, la date d’ajout et de dernière connexion. Gardé jusqu’au retrait de la machine ou à la suppression du compte.")}</li>
            <li>{t!("Your sessions: a hash of the token, the name of the browser (for example “Firefox on Linux”) and the dates. A session is erased after 30 days without use. An account keeps 20 at most.", "Vos sessions : une empreinte du jeton, le nom du navigateur (par exemple « Firefox on Linux ») et les dates. Une session est effacée après 30 jours sans utilisation. Un compte en garde 20 au plus.")}</li>
            <li>{t!("The browsers already used: a hash of a random token and the date, for 180 days.", "Les navigateurs déjà utilisés : une empreinte d’un jeton aléatoire et la date, pendant 180 jours.")}</li>
            <li>{t!("The days on which the account was used, for 30 days, to count the active accounts.", "Les jours où le compte a servi, pendant 30 jours, pour compter les comptes actifs.")}</li>
            <li>{t!("The invitation and new password links: a hash of their code, until they are used or expire (24 hours or 1 hour).", "Les liens d’invitation et de nouveau mot de passe : une empreinte de leur code, jusqu’à leur utilisation ou leur expiration (24 heures ou 1 heure).")}</li>
        </ul>
        <p>{t!("What has expired (sessions, browsers, links, days of activity) is erased by a clean-up that runs every hour. An account is not erased on its own. No e-mail address is asked for.", "Ce qui a expiré (sessions, navigateurs, liens, jours d’activité) est effacé par un ménage qui passe toutes les heures. Un compte ne s’efface pas tout seul. Aucune adresse e-mail n’est demandée.")}</p>

        <h2>{t!("What stays in memory only", "Ce qui ne reste qu’en mémoire")}</h2>
        <p>{t!("A request to add a machine (name, system, version and IP address) disappears after 20 minutes at most. The counters that slow down password attempts and account creations (by IP address and by name) are lost when the server restarts.", "Une demande d’ajout de machine (nom, système, version et adresse IP) disparaît au bout de 20 minutes au plus. Les compteurs qui freinent les essais de mot de passe et les créations de comptes (par adresse IP et par nom) sont perdus au redémarrage du serveur.")}</p>

        <h2>{t!("The content of your work", "Le contenu de votre travail")}</h2>
        <p>{t!("What passes between your browser and your machines is encrypted end to end. The server passes it on without being able to read it, and does not record it. It does, however, serve the web page itself: whoever controls the server could change that page.", "Ce qui passe entre votre navigateur et vos machines est chiffré de bout en bout. Le serveur le transmet sans pouvoir le lire et ne l’enregistre pas. Il fournit cependant la page web elle-même : la personne qui contrôle le serveur pourrait la modifier.")}</p>

        <h2>{t!("Logs", "Journaux")}</h2>
        <p>{t!("The logs of the server note sign-ins, refusals, added machines and created and deleted accounts, with the IP address and the name of the account. The proxy server in front of it may also note the requests (IP address, page asked for, browser). ", "Les journaux du serveur notent les connexions, les refus, les ajouts de machines et les créations et suppressions de comptes, avec l’adresse IP et le nom du compte. Le serveur mandataire placé devant lui peut aussi noter les requêtes (adresse IP, page demandée, navigateur). ")}{logs_kept(legal.log_days)}</p>

        <h2>{t!("Why this data", "Pourquoi ces données")}</h2>
        <p>{t!("The account, the machines and the sessions are used to provide the service you ask for (performance of the contract). The logs, the counters and the days of activity are used to protect the service and to know whether it is used (legitimate interest).", "Le compte, les machines et les sessions servent à fournir le service que vous demandez (exécution du contrat). Les journaux, les compteurs et les jours d’activité servent à protéger le service et à savoir s’il est utilisé (intérêt légitime).")}</p>

        <h2>{t!("Who has access to it", "Qui y a accès")}</h2>
        <p>{t!("The person who administers the server, and its host. The other members see nothing about you. The data is neither sold nor passed on to third parties. The page loads no script, font, tracker or measuring tool from another site.", "La personne qui administre le serveur, et son hébergeur. Les autres membres ne voient rien de vous. Les données ne sont ni vendues ni transmises à des tiers. La page ne charge aucun script, police, traceur ou outil de mesure venant d’un autre site.")}</p>

        <h2>{t!("Cookies and browser storage", "Cookies et stockage du navigateur")}</h2>
        <ul>
            <li>{t!("__Host-rustycrew_connect: keeps you signed in, for 30 days after your last visit.", "__Host-rustycrew_connect : vous garde connecté, 30 jours après la dernière visite.")}</li>
            <li>{t!("__Host-rustycrew_browser: recognises a browser already used, so that another person’s attempts on your name do not lock you out, for 180 days.", "__Host-rustycrew_browser : reconnaît un navigateur déjà utilisé, pour que les essais d’une autre personne sur votre nom ne vous bloquent pas, 180 jours.")}</li>
        </ul>
        <p>{t!("These two cookies are necessary for the service, so there is no consent banner. The keys that open your machines, your display settings and your drafts stay in the storage of your browser; “Sign out and forget” erases them.", "Ces deux cookies sont nécessaires au service, il n’y a donc pas de bandeau de consentement. Les clés qui ouvrent vos machines, vos réglages d’affichage et vos brouillons restent dans le stockage de votre navigateur ; « Se déconnecter et oublier » les efface.")}</p>

        <h2>{t!("Deleting your account", "Supprimer votre compte")}</h2>
        <p>{t!("Sign in, open Settings, then “Delete my account”. The account, its machines, its sessions and its activity are erased from the database at once. The logs and the backups made before the deletion still contain them for as long as they are kept. If your account is disabled, write to the contact above.", "Connectez-vous, ouvrez les Réglages, puis « Supprimer mon compte ». Le compte, ses machines, ses sessions et son activité sont effacés tout de suite de la base. Les journaux et les sauvegardes faites avant la suppression les contiennent encore tant qu’ils sont conservés. Si votre compte est désactivé, écrivez au contact ci-dessus.")}</p>

        <h2>{t!("Your rights", "Vos droits")}</h2>
        <p>{t!("You can ask for access to your data, for it to be corrected, erased, ported or for its processing to be restricted, and you can object to a processing, by writing to the contact above. You can also lodge a complaint with the CNIL, the French data protection authority (cnil.fr).", "Vous pouvez demander l’accès à vos données, leur correction, leur effacement, leur portabilité ou la limitation de leur traitement, et vous opposer à un traitement, en écrivant au contact ci-dessus. Vous pouvez aussi saisir la CNIL (cnil.fr).")}</p>
    }
}

#[component]
fn Terms(legal: Legal) -> impl IntoView {
    view! {
        <p>{t!("This server relays the connection between your devices and your RustyCrew machines. By creating an account or using one, you accept these terms.", "Ce serveur relaie la connexion entre vos appareils et vos machines RustyCrew. En créant un compte ou en l’utilisant, vous acceptez ces conditions.")}</p>
        <h2>{t!("Accepted use", "Usage accepté")}</h2>
        <ul>
            <li>{t!("Only add machines that are yours or that you have the right to use.", "N’ajoutez que des machines qui sont à vous ou que vous avez le droit d’utiliser.")}</li>
            <li>{t!("Do not use the service for an illegal activity.", "N’utilisez pas le service pour une activité illégale.")}</li>
            <li>{t!("Do not try to access the account or the machines of another person, or to disrupt the server.", "N’essayez pas d’accéder au compte ou aux machines d’une autre personne, ni de gêner le serveur.")}</li>
            <li>{t!("Do not create accounts in bulk, and do not use the relay for anything other than RustyCrew.", "Ne créez pas de comptes en série et ne vous servez pas du relais pour autre chose que RustyCrew.")}</li>
        </ul>
        <h2>{t!("Your account", "Votre compte")}</h2>
        <p>{t!("Keep your password to yourself. What is done on your machines with your account and your approved devices is your responsibility.", "Gardez votre mot de passe pour vous. Ce qui est fait sur vos machines avec votre compte et vos appareils approuvés est de votre responsabilité.")}</p>
        <h2>{t!("No warranty", "Pas de garantie")}</h2>
        <p>{t!("The service is provided as it is. It can be slow, interrupted or stopped, with no commitment to availability. Keep your important data on your machines, and backed up.", "Le service est fourni tel quel. Il peut être lent, interrompu ou arrêté, sans engagement de disponibilité. Gardez vos données importantes sur vos machines et sauvegardées.")}</p>
        <h2>{t!("End of an account", "Fin d’un compte")}</h2>
        <p>{t!("The person in charge can disable or delete an account that does not respect these terms or that puts the service at risk. You can delete your account at any time.", "Le responsable peut désactiver ou supprimer un compte qui ne respecte pas ces conditions ou qui met le service en danger. Vous pouvez supprimer votre compte à tout moment.")}</p>
        <h2>{t!("Contact", "Contact")}</h2>
        {written(&legal.contact)}
    }
}
