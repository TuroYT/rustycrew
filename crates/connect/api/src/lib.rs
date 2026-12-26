//! What a Connect server and its pages say to each other: JSON over a few HTTP routes.
//!
//! Errors are the `RpcError` of `rustycrew-proto`, with a message to show as it is. The same
//! rules for names and passwords run on both sides.

#[cfg(feature = "address")]
pub mod address;
pub mod link;

use serde::{Deserialize, Serialize};

/// Name of the `<meta>` tag by which the page knows that Connect serves it.
pub const PAGE_MARK: &str = "rustycrew-connect";

pub const MAX_NAME_CHARS: usize = 32;
pub const MIN_PASSWORD_CHARS: usize = 12;
/// Enough for any phrase, and little to hash.
pub const MAX_PASSWORD_BYTES: usize = 1024;
/// Most machines that the owner can allow for each account.
pub const MOST_MACHINES: u32 = 500;

/// Milliseconds since 1970.
pub type Millis = i64;

/// What the page should show. `GET /api/state`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum State {
    /// Nobody owns this server yet.
    Setup,
    SignIn,
    SignedIn(Me),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Owner,
    Member,
}

/// Who is signed in, and on what server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Me {
    pub name: String,
    pub role: Role,
    /// The version of the Connect server.
    pub version: String,
    /// When a backup was put back, until the owner has seen it. Only the owner is told.
    pub restored_at: Option<Millis>,
}

/// `POST /api/setup`: makes the account of the owner.
#[derive(Clone, Deserialize, Serialize)]
pub struct SetUp {
    /// From the log of the server.
    pub code: String,
    pub name: String,
    pub password: String,
    /// Names this browser in the list of sessions.
    pub browser: String,
}

/// `POST /api/reset`: gives the owner a new password.
#[derive(Clone, Deserialize, Serialize)]
pub struct Reset {
    /// Printed by `rustycrew-connect reset-owner`.
    pub code: String,
    pub password: String,
    pub browser: String,
}

/// `POST /api/sign-in`
#[derive(Clone, Deserialize, Serialize)]
pub struct SignIn {
    pub name: String,
    pub password: String,
    pub browser: String,
}

/// `POST /api/password`: ends every other session of the account.
#[derive(Clone, Deserialize, Serialize)]
pub struct ChangePassword {
    pub current: String,
    pub new: String,
}

/// A machine of the account, in a [`link::MachineList`]. `DELETE /api/machines/{id}`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Machine {
    pub id: String,
    /// As the machine calls itself. Two may have the same.
    pub name: String,
    pub version: String,
    /// Its public key, 64 hexadecimal digits. A browser that is approved on the machine pinned
    /// it, and does not believe this one.
    #[serde(default)]
    pub key: String,
    pub online: bool,
    pub added_at: Millis,
    /// `None` when it was never online.
    pub last_seen_at: Option<Millis>,
}

/// A browser that is signed in. `GET /api/sessions`, `DELETE /api/sessions/{id}`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: i64,
    pub name: String,
    pub created_at: Millis,
    pub last_seen_at: Millis,
    /// The one that asks.
    pub current: bool,
}

/// What the owner decides. `GET` and `PUT /api/settings`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub machines_per_account: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            machines_per_account: 20,
        }
    }
}

impl Settings {
    pub fn check(&self) -> Result<(), String> {
        if (1..=MOST_MACHINES).contains(&self.machines_per_account) {
            Ok(())
        } else {
            Err(format!("Choose a number from 1 to {MOST_MACHINES}."))
        }
    }
}

/// A person with an account on the server. `GET /api/members`, for the owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub role: Role,
    /// Cannot sign in, and has no open connection.
    pub disabled: bool,
    pub machines: u32,
    pub created_at: Millis,
    /// The last use of any of its sessions. `None` when it never signed in.
    pub last_seen_at: Option<Millis>,
}

/// A link that was made and not used yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invitation {
    pub id: i64,
    /// The name of the member who chooses a new password with it. `None` for a new member.
    pub member: Option<String>,
    pub expires_at: Millis,
}

/// `GET /api/members`: who is here, and what is waiting for someone to use it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Members {
    pub members: Vec<Member>,
    pub invitations: Vec<Invitation>,
}

/// `POST /api/invitations`: a link for a new member, or for a new password of a member.
/// `DELETE /api/invitations/{id}` cancels one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    /// The id of the member to reset. `None` invites someone new.
    pub member: Option<String>,
}

/// The answer to an [`Invite`]. The code is not kept in a form that can be shown again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invited {
    pub code: String,
    pub expires_at: Millis,
}

/// `PUT /api/members/{id}`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disable {
    pub disabled: bool,
}

/// `POST /api/join/look`: what a code is for.
#[derive(Clone, Deserialize, Serialize)]
pub struct Look {
    pub code: String,
}

/// What the person who has a link is asked to do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "for", rename_all = "snake_case")]
pub enum Joining {
    /// Choose a name and a password.
    Account,
    /// Choose a new password for this member.
    Password { name: String },
}

/// `POST /api/join`: uses a link. The name is for a new member and ignored otherwise.
#[derive(Clone, Deserialize, Serialize)]
pub struct Join {
    pub code: String,
    pub name: String,
    pub password: String,
    pub browser: String,
}

/// ASCII only, so that no name looks like another one.
pub fn check_name(name: &str) -> Result<(), String> {
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
    if name.is_empty() {
        Err("Type a name.".into())
    } else if !name.bytes().all(allowed) {
        Err("Use only letters from A to Z, digits, dots, dashes and underscores.".into())
    } else if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        Err("Start the name with a letter or a digit.".into())
    } else if name.len() > MAX_NAME_CHARS {
        Err(format!("Use {MAX_NAME_CHARS} characters at most."))
    } else {
        Ok(())
    }
}

/// For a new password. An existing one is only compared.
pub fn check_password(password: &str) -> Result<(), String> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        Err(format!("Use {MIN_PASSWORD_CHARS} characters or more."))
    } else if password.len() > MAX_PASSWORD_BYTES {
        Err("This password is too long.".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain_ascii() {
        let longest = "a".repeat(MAX_NAME_CHARS);
        for good in ["a", "7", "Ada.L-1_x", &longest] {
            assert_eq!(check_name(good), Ok(()), "{good}");
        }
        let long = "a".repeat(MAX_NAME_CHARS + 1);
        // The third one has a Cyrillic letter.
        for bad in ["", " ", "аda", "é", "a b", "-a", ".a", "a/b", &long] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn passwords_are_counted_in_characters_and_bounded_in_bytes() {
        assert!(check_password("").is_err());
        assert!(check_password(&"é".repeat(MIN_PASSWORD_CHARS - 1)).is_err());
        assert!(check_password(&"é".repeat(MIN_PASSWORD_CHARS)).is_ok());
        assert!(check_password(&"é".repeat(MAX_PASSWORD_BYTES / 2)).is_ok());
        assert!(check_password(&"a".repeat(MAX_PASSWORD_BYTES + 1)).is_err());
    }

    #[test]
    fn the_number_of_machines_has_two_ends() {
        let check = |machines_per_account| {
            Settings {
                machines_per_account,
            }
            .check()
            .is_ok()
        };
        assert!(!check(0) && check(1) && check(MOST_MACHINES) && !check(MOST_MACHINES + 1));
    }

    #[test]
    fn what_a_link_is_for_is_tagged() {
        let json = serde_json::to_string(&Joining::Account).unwrap();
        assert_eq!(json, r#"{"for":"account"}"#);
        let reset = Joining::Password { name: "bob".into() };
        let json = serde_json::to_string(&reset).unwrap();
        assert_eq!(serde_json::from_str::<Joining>(&json).unwrap(), reset);
    }

    #[test]
    fn the_state_is_tagged() {
        let json = serde_json::to_string(&State::SignIn).unwrap();
        assert_eq!(json, r#"{"state":"sign_in"}"#);
        let me = State::SignedIn(Me {
            name: "ada".into(),
            role: Role::Owner,
            version: "1".into(),
            restored_at: None,
        });
        let json = serde_json::to_string(&me).unwrap();
        assert_eq!(serde_json::from_str::<State>(&json).unwrap(), me);
    }
}
