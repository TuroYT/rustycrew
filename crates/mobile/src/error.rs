//! What can go wrong, in words that the shell shows as they are.

use rustycrew_i18n::{t, tf};
use rustycrew_peer::{Misuse, Versions};
use std::fmt;

/// Kotlin gets one class per case, with the sentence as its message.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Error)]
#[uniffi(flat_error)]
pub enum CoreError {
    BadAddress(String),
    BadCode,
    NotALink,
    Unreachable {
        address: String,
        reason: String,
    },
    NotAMachine {
        address: String,
        reason: String,
    },
    Certificate {
        address: String,
        reason: String,
    },
    Busy(String),
    WrongMachine(String),
    CodeRefused,
    NotApproved(String),
    AlreadyPaired(String),
    UpdateMachine(String),
    UpdateApp(String),
    Dropped(String),
    Offline(String),
    NotListed(String),
    BadConnect(String),
    ConnectUnreachable {
        address: String,
        reason: String,
    },
    NotConnect {
        address: String,
        reason: String,
    },
    /// What the server says about a refusal, which is not the app's own word.
    Connect {
        address: String,
        message: String,
    },
    OtherConnect(String),
    SignedOut(String),
    NeedsConnect(String),
    UnknownMachine,
    Keystore(String),
    Storage(String),
    BadRelease(String),
    Start(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let words = match self {
            Self::BadAddress(address) => tf!(
                "\"{address}\" is not an address. It looks like http://192.168.1.4:4577.",
                "« {address} » n’est pas une adresse. Elle ressemble à http://192.168.1.4:4577."
            ),
            Self::BadCode => t!(
                "A pairing code has 12 letters and digits, such as 7K2M-9QXD-0HTR.",
                "Un code d’association a 12 lettres et chiffres, comme 7K2M-9QXD-0HTR."
            )
            .to_owned(),
            Self::NotALink => t!(
                "This is not a pairing link of RustyCrew.",
                "Ce n’est pas un lien d’association de RustyCrew."
            )
            .to_owned(),
            Self::Unreachable { address, reason } => tf!(
                "{address} does not answer ({reason}). Check that RustyCrew runs there and that this phone is on the same network or on Tailscale.",
                "{address} ne répond pas ({reason}). Vérifiez que RustyCrew y tourne et que ce téléphone est sur le même réseau ou sur Tailscale."
            ),
            Self::NotAMachine { address, reason } => tf!(
                "{address} answers, but not as a RustyCrew machine that this app can talk to ({reason}). Check the address, and update RustyCrew there.",
                "{address} répond, mais pas comme une machine RustyCrew à laquelle cette appli peut parler ({reason}). Vérifiez l’adresse et mettez RustyCrew à jour sur cette machine."
            ),
            Self::Certificate { address, reason } => tf!(
                "The certificate of {address} was refused: {reason}.",
                "Le certificat de {address} a été refusé : {reason}."
            ),
            Self::Busy(place) => tf!(
                "{place} has too many connections waiting. Try again in a minute.",
                "{place} a trop de connexions en attente. Réessayez dans une minute."
            ),
            Self::WrongMachine(place) => tf!(
                "Another machine answers at {place}. Its key is not the one of the machine you approved, so nothing was sent to it.",
                "Une autre machine répond à {place}. Sa clé n’est pas celle de la machine que vous avez approuvée : rien ne lui a été envoyé."
            ),
            Self::CodeRefused => t!(
                "The code is wrong, already used or expired. Create a new one with rustycrew pair.",
                "Le code est faux, déjà utilisé ou expiré. Créez-en un autre avec rustycrew pair."
            )
            .to_owned(),
            Self::NotApproved(place) => tf!(
                "This phone is no longer approved on {place}. Pair it again to use this machine.",
                "Ce téléphone n’est plus autorisé sur {place}. Associez-le à nouveau pour utiliser cette machine."
            ),
            Self::AlreadyPaired(place) => tf!(
                "{place} is already approved on this phone.",
                "{place} est déjà autorisée sur ce téléphone."
            ),
            Self::UpdateMachine(place) => tf!(
                "RustyCrew on {place} is too old for this app. Update it there, then try again.",
                "RustyCrew sur {place} est trop ancien pour cette appli. Mettez-le à jour sur la machine, puis réessayez."
            ),
            Self::UpdateApp(place) => tf!(
                "This app is too old for {place}. Update the app, then try again.",
                "Cette appli est trop ancienne pour {place}. Mettez-la à jour, puis réessayez."
            ),
            Self::Dropped(place) => tf!(
                "The connection to {place} dropped. Try again.",
                "La connexion à {place} a été coupée. Réessayez."
            ),
            Self::Offline(name) => tf!(
                "{name} is offline. It has to be on, with RustyCrew running.",
                "{name} est hors ligne. La machine doit être allumée, avec RustyCrew lancé."
            ),
            Self::NotListed(name) => tf!(
                "{name} is not in the list of your Connect account. Link it again there.",
                "{name} n’est pas dans la liste de votre compte Connect. Reliez-la à nouveau."
            ),
            Self::BadConnect(address) => tf!(
                "That is not the address of a Connect server: {address}.",
                "Ce n’est pas l’adresse d’un serveur Connect : {address}."
            ),
            Self::ConnectUnreachable { address, reason } => tf!(
                "{address} cannot be reached: {reason}.",
                "{address} est injoignable : {reason}."
            ),
            Self::NotConnect { address, reason } => tf!(
                "{address} does not answer like a Connect server ({reason}). Check the address, and that its proxy lets WebSockets through.",
                "{address} ne répond pas comme un serveur Connect ({reason}). Vérifiez l’adresse et que son proxy laisse passer les WebSockets."
            ),
            Self::Connect { address, message } => {
                tf!("{address} says: {message}", "{address} indique : {message}")
            }
            Self::OtherConnect(address) => tf!(
                "This phone is signed in at {address}.",
                "Ce téléphone est connecté à {address}."
            ),
            Self::SignedOut(address) => tf!(
                "Your session at {address} has ended. Sign in again in the list of machines to reach them from anywhere.",
                "Votre session sur {address} est terminée. Reconnectez-vous dans la liste des machines pour les joindre de partout."
            ),
            Self::NeedsConnect(address) => tf!(
                "This machine is reached through {address}. Sign in there first.",
                "Cette machine est jointe par {address}. Connectez-vous-y d’abord."
            ),
            Self::UnknownMachine => t!(
                "This machine is no longer in the list.",
                "Cette machine n’est plus dans la liste."
            )
            .to_owned(),
            Self::Keystore(error) => tf!(
                "The phone's key store failed: {error}",
                "Le coffre de clés du téléphone a échoué : {error}"
            ),
            Self::Storage(error) => tf!(
                "The list of machines could not be read or saved: {error}",
                "Impossible de lire ou d’enregistrer la liste des machines : {error}"
            ),
            Self::BadRelease(error) => tf!(
                "GitHub answered something else than a release of RustyCrew: {error}",
                "GitHub a répondu autre chose qu’une version de RustyCrew : {error}"
            ),
            Self::Start(error) => tf!(
                "The app could not start its network part: {error}",
                "L’appli n’a pas pu démarrer sa partie réseau : {error}"
            ),
        };
        f.write_str(&words)
    }
}

impl std::error::Error for CoreError {}

impl CoreError {
    /// Which side is too old, when no version fits.
    pub(crate) fn versions(ours: Versions, theirs: Versions, place: &str) -> Self {
        if theirs.newest < ours.oldest {
            Self::UpdateMachine(place.to_owned())
        } else {
            Self::UpdateApp(place.to_owned())
        }
    }

    /// The circuit ended under a call, which only happens when the other end closed it.
    pub(crate) fn ended(_: Misuse, place: &str) -> Self {
        Self::Dropped(place.to_owned())
    }

    /// The same failure, met on the way to a Connect server.
    pub(crate) fn of_connect(self, origin: &str) -> Self {
        let address = origin.to_owned();
        match self {
            Self::Unreachable { reason, .. } => Self::ConnectUnreachable { address, reason },
            Self::NotAMachine { reason, .. } => Self::NotConnect { address, reason },
            other => other,
        }
    }

    /// How much a failure says when every address of a machine failed. The highest is shown.
    pub(crate) fn weight(&self) -> u8 {
        match self {
            Self::Unreachable { .. } => 0,
            Self::NotAMachine { .. }
            | Self::Dropped(_)
            | Self::NotListed(_)
            | Self::ConnectUnreachable { .. }
            | Self::NotConnect { .. } => 1,
            Self::Certificate { .. } | Self::Offline(_) => 2,
            Self::WrongMachine(_) => 3,
            Self::Busy(_) | Self::SignedOut(_) => 4,
            _ => 5,
        }
    }
}
