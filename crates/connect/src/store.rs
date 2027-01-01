//! Accounts, sessions, machines and settings. Everything that belongs to an account takes the
//! account, and finds nothing of another one.

use crate::{
    db::{self, Db},
    util::new_id,
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use rustycrew_connect_api::{
    Invitation, Joining, Legal, Machine, Member, Members, Millis, Overview, Registration, Role,
    Session, Settings,
};
use std::path::Path;

pub const DAY: Millis = 24 * 60 * 60 * 1000;
/// A session ends after this long without use.
pub const SESSION_IDLE: Millis = 30 * DAY;
/// A browser that has not signed in for this long is a stranger again.
pub const BROWSER_IDLE: Millis = 180 * DAY;
/// How precisely the last use of a session is known.
const TOUCH_EVERY: Millis = 10 * 60 * 1000;
/// How long the code of `reset-owner` works, and the link that gives a member a new password.
pub const RESET_LIFETIME: Millis = 60 * 60 * 1000;
/// How long the link for a new member works.
pub const INVITATION_LIFETIME: Millis = DAY;
/// Most links that may wait to be used.
pub const MOST_INVITATIONS: i64 = 20;
/// Most sessions, and most known browsers, of one account. The ones used longest ago go first.
pub const MOST_SESSIONS: i64 = 20;
/// Days for which the use of an account is remembered, today included.
pub const ACTIVITY_DAYS: i64 = 30;

const SETUP_CODE: &str = "setup_code";
const RESET_CODE: &str = "reset_code";
const RESET_EXPIRES: &str = "reset_expires_at";
const RESTORED: &str = "restored_at";
const MACHINES: &str = "machines_per_account";
const SIGN_UP: &str = "open_sign_up";
const MAX_ACCOUNTS: &str = "max_accounts";
const PUBLISHER: &str = "legal_publisher";
const CONTACT: &str = "legal_contact";
const HOST: &str = "legal_host";
const LOG_DAYS: &str = "legal_log_days";

pub struct Store {
    db: Db,
}

/// An account as sign-in sees it.
#[derive(Clone, Debug)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub password_hash: String,
    pub disabled: bool,
}

/// The session that a request comes with.
#[derive(Clone, Debug)]
pub struct Visit {
    pub session: i64,
    pub account: Account,
}

/// What became of a request for a link.
#[derive(Debug, PartialEq, Eq)]
pub enum Made {
    Link {
        id: i64,
        expires_at: Millis,
    },
    /// There is no such member: the owner has no link of this kind.
    NoMember,
    Disabled,
    Crowded,
}

/// What became of the use of a link.
#[derive(Debug)]
pub enum Entered {
    /// Wrong, used, expired, or cancelled.
    Wrong,
    /// Another account has this name already. The link is still good.
    Taken,
    Done(Account),
}

/// What became of a stranger who wanted an account.
#[derive(Debug)]
pub enum SignedUp {
    /// Accounts are by invitation, or the server has no owner yet.
    Closed,
    /// The server has as many accounts as its owner allows.
    Full,
    Taken,
    Done(Account),
}

/// The digests of the two tokens that a browser gets when it signs in.
#[derive(Clone, Debug)]
pub struct NewSession {
    pub token_hash: String,
    pub browser_hash: String,
    /// Shown in the list of sessions.
    pub name: String,
    /// The digests of the tokens that the browser had, of the session and of its own. They
    /// stop working.
    pub replaces: [Option<String>; 2],
}

/// A machine that is being added.
#[derive(Clone, Debug)]
pub struct NewMachine {
    pub name: String,
    pub public_key: Vec<u8>,
    pub token_hash: String,
    pub version: String,
}

/// The machine behind a token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownMachine {
    pub id: String,
    /// The id of its account.
    pub account: String,
    pub name: String,
}

/// How signing a browser in went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
    Session {
        /// The sessions that ended to make room for this one: the one it takes the place of,
        /// and those beyond the most that an account keeps.
        replaced: Vec<i64>,
    },
    /// The account got another password, or was disabled, after the password was checked.
    Stale,
}

/// What a token of a machine stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    Machine(KnownMachine),
    /// Its account is disabled. The machine is still in the list.
    Disabled,
    Unknown,
}

/// How adding a machine went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Added {
    /// Its id. The same as before when the account already had a machine with this key.
    Machine(String),
    /// The account has as many as the settings allow.
    Full(u32),
}

impl Store {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            db: Db::spawn(db::connect(path)?)?,
        })
    }

    /// For `/healthz`.
    pub async fn check(&self) -> anyhow::Result<()> {
        self.db
            .run(|tx| tx.query_row("SELECT 1", [], |_| Ok(())))
            .await
    }

    pub async fn has_owner(&self) -> anyhow::Result<bool> {
        self.db.run(has_owner).await
    }

    /// Replaces the setup code, unless there is an owner. Returns whether it did.
    pub async fn offer_setup(&self, code_hash: String) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                if has_owner(tx)? {
                    return Ok(false);
                }
                set(tx, SETUP_CODE, &code_hash)?;
                Ok(true)
            })
            .await
    }

    pub async fn setup_code_is(&self, code_hash: String) -> anyhow::Result<bool> {
        self.db.run(move |tx| is_setup_code(tx, &code_hash)).await
    }

    /// Uses the setup code to make the owner. `None` when the code is not valid any more.
    pub async fn create_owner(
        &self,
        code_hash: String,
        name: String,
        password_hash: String,
        now: Millis,
    ) -> anyhow::Result<Option<Account>> {
        self.db
            .run(move |tx| {
                if !is_setup_code(tx, &code_hash)? {
                    return Ok(None);
                }
                clear(tx, SETUP_CODE)?;
                insert_account(tx, &name, &password_hash, Role::Owner, now).map(Some)
            })
            .await
    }

    pub async fn reset_code_is(&self, code_hash: String, now: Millis) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| is_reset_code(tx, &code_hash, now))
            .await
    }

    /// Uses the code of `reset-owner`: a new password, every session ended, every browser
    /// forgotten. `None` when the code is not valid any more.
    pub async fn reset_owner(
        &self,
        code_hash: String,
        password_hash: String,
        now: Millis,
    ) -> anyhow::Result<Option<Account>> {
        self.db
            .run(move |tx| {
                if !is_reset_code(tx, &code_hash, now)? {
                    return Ok(None);
                }
                clear(tx, RESET_CODE)?;
                clear(tx, RESET_EXPIRES)?;
                let mut owner: Account =
                    tx.query_row(&account_where("role = 'owner'"), [], account_row)?;
                set_password(tx, &owner.id, &password_hash)?;
                owner.password_hash = password_hash;
                tx.execute("DELETE FROM sessions WHERE account_id = ?1", [&owner.id])?;
                Ok(Some(owner))
            })
            .await
    }

    pub async fn account_by_name(&self, name: String) -> anyhow::Result<Option<Account>> {
        self.db
            .run(move |tx| {
                tx.query_row(&account_where("name = ?1"), [name], account_row)
                    .optional()
            })
            .await
    }

    /// The account that this browser signed in to before.
    pub async fn browser_account(
        &self,
        browser_hash: String,
        now: Millis,
    ) -> anyhow::Result<Option<String>> {
        self.db
            .run(move |tx| {
                tx.query_row(
                    "SELECT account_id FROM browsers WHERE token_hash = ?1 AND last_used_at > ?2",
                    params![browser_hash, now - BROWSER_IDLE],
                    |row| row.get(0),
                )
                .optional()
            })
            .await
    }

    /// Signs a browser in, and forgets sessions and browsers that nobody used for long.
    ///
    /// `account` is as it was when its password was checked. That check takes a while, and a
    /// reset in the meantime must not leave a session made with the old password.
    pub async fn add_session(
        &self,
        account: Account,
        session: NewSession,
        now: Millis,
    ) -> anyhow::Result<Opened> {
        self.db
            .run(move |tx| {
                if !is_current(tx, &account)? {
                    return Ok(Opened::Stale);
                }
                let account = account.id;
                tx.execute(
                    "DELETE FROM sessions WHERE last_seen_at <= ?1",
                    [now - SESSION_IDLE],
                )?;
                tx.execute(
                    "DELETE FROM browsers WHERE last_used_at <= ?1",
                    [now - BROWSER_IDLE],
                )?;
                let [old_session, old_browser] = &session.replaces;
                let mut replaced: Vec<i64> = tx
                    .query_row(
                        "DELETE FROM sessions WHERE token_hash = ?1 RETURNING id",
                        [old_session],
                        |row| row.get(0),
                    )
                    .optional()?
                    .into_iter()
                    .collect();
                tx.execute("DELETE FROM browsers WHERE token_hash = ?1", [old_browser])?;
                tx.execute(
                    "INSERT INTO sessions (token_hash, account_id, name, created_at, last_seen_at)
                     VALUES (?1, ?2, ?3, ?4, ?4)",
                    params![session.token_hash, account, session.name, now],
                )?;
                know_browser(tx, &session.browser_hash, &account, now)?;
                let mut rows = tx.prepare(
                    "DELETE FROM sessions WHERE account_id = ?1 AND id NOT IN
                     (SELECT id FROM sessions WHERE account_id = ?1
                      ORDER BY last_seen_at DESC, id DESC LIMIT ?2)
                     RETURNING id",
                )?;
                let crowded = rows.query_map(params![account, MOST_SESSIONS], |row| row.get(0))?;
                for id in crowded {
                    replaced.push(id?);
                }
                tx.execute(
                    "DELETE FROM browsers WHERE account_id = ?1 AND token_hash NOT IN
                     (SELECT token_hash FROM browsers WHERE account_id = ?1
                      ORDER BY token_hash = ?3 DESC, last_used_at DESC LIMIT ?2)",
                    params![account, MOST_SESSIONS, session.browser_hash],
                )?;
                note_use(tx, &account, now)?;
                Ok(Opened::Session { replaced })
            })
            .await
    }

    /// Who a session belongs to, if it still works. Notes that it is used.
    pub async fn visit(&self, token_hash: String, now: Millis) -> anyhow::Result<Option<Visit>> {
        self.db
            .run(move |tx| {
                let found = tx
                    .query_row(
                        "SELECT a.id, a.name, a.role, a.password_hash, a.disabled_at, s.id, s.last_seen_at
                         FROM sessions s JOIN accounts a ON a.id = s.account_id
                         WHERE s.token_hash = ?1 AND s.last_seen_at > ?2 AND a.disabled_at IS NULL",
                        params![token_hash, now - SESSION_IDLE],
                        |row| {
                            let visit = Visit {
                                account: account_row(row)?,
                                session: row.get(5)?,
                            };
                            Ok((visit, row.get::<_, Millis>(6)?))
                        },
                    )
                    .optional()?;
                let Some((visit, seen)) = found else {
                    return Ok(None);
                };
                if now - seen >= TOUCH_EVERY {
                    note_use(tx, &visit.account.id, now)?;
                    tx.execute(
                        "UPDATE sessions SET last_seen_at = ?1 WHERE id = ?2",
                        params![now, visit.session],
                    )?;
                }
                Ok(Some(visit))
            })
            .await
    }

    /// The sessions of an account, the one used last first.
    pub async fn sessions(
        &self,
        account: String,
        current: i64,
        now: Millis,
    ) -> anyhow::Result<Vec<Session>> {
        self.db
            .run(move |tx| {
                let mut rows = tx.prepare(
                    "SELECT id, name, created_at, last_seen_at FROM sessions
                     WHERE account_id = ?1 AND last_seen_at > ?2 ORDER BY last_seen_at DESC, id DESC",
                )?;
                let rows = rows.query_map(params![account, now - SESSION_IDLE], |row| {
                    let id = row.get(0)?;
                    Ok(Session {
                        id,
                        name: row.get(1)?,
                        created_at: row.get(2)?,
                        last_seen_at: row.get(3)?,
                        current: id == current,
                    })
                })?;
                rows.collect()
            })
            .await
    }

    /// Returns whether the account had this session.
    pub async fn end_session(&self, account: String, session: i64) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                let ended = tx.execute(
                    "DELETE FROM sessions WHERE id = ?1 AND account_id = ?2",
                    params![session, account],
                )?;
                Ok(ended > 0)
            })
            .await
    }

    /// Changes the password, ends every session but one, and forgets every browser but one.
    /// Returns false, and changes nothing, when `visit` is not true any more: its session ended,
    /// or the password that was checked is not the one of the account now.
    pub async fn change_password(
        &self,
        visit: Visit,
        password_hash: String,
        browser_hash: Option<String>,
        now: Millis,
    ) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                let account = &visit.account.id;
                let is_open: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM sessions WHERE id = ?1 AND account_id = ?2)",
                    params![visit.session, account],
                    |row| row.get(0),
                )?;
                if !is_open || !is_current(tx, &visit.account)? {
                    return Ok(false);
                }
                set_password(tx, account, &password_hash)?;
                tx.execute(
                    "DELETE FROM sessions WHERE account_id = ?1 AND id != ?2",
                    params![account, visit.session],
                )?;
                if let Some(browser) = browser_hash {
                    know_browser(tx, &browser, account, now)?;
                }
                Ok(true)
            })
            .await
    }

    /// Everyone who has an account, the owner first, and the links that wait.
    pub async fn members(&self, now: Millis) -> anyhow::Result<Members> {
        self.db
            .run(move |tx| {
                let mut rows = tx.prepare(
                    "SELECT a.id, a.name, a.role, a.disabled_at, a.created_at,
                            (SELECT count(*) FROM machines m WHERE m.account_id = a.id),
                            a.last_seen_at
                     FROM accounts a ORDER BY a.role = 'member', a.name",
                )?;
                let members = rows.query_map([], |row| {
                    Ok(Member {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        role: role_of(&row.get::<_, String>(2)?),
                        disabled: row.get::<_, Option<Millis>>(3)?.is_some(),
                        created_at: row.get(4)?,
                        machines: row.get(5)?,
                        last_seen_at: row.get(6)?,
                    })
                })?;
                let members = members.collect::<Result<_, _>>()?;
                let mut rows = tx.prepare(
                    "SELECT i.id, a.name, i.expires_at FROM invitations i
                     LEFT JOIN accounts a ON a.id = i.account_id
                     WHERE i.expires_at > ?1 ORDER BY i.created_at, i.id",
                )?;
                let invitations = rows.query_map([now], |row| {
                    Ok(Invitation {
                        id: row.get(0)?,
                        member: row.get(1)?,
                        expires_at: row.get(2)?,
                    })
                })?;
                Ok(Members {
                    members,
                    invitations: invitations.collect::<Result<_, _>>()?,
                })
            })
            .await
    }

    /// Makes a link, for a new member or, when `member` is given, to choose a new password. A
    /// member has one such link at a time: the new one replaces the old.
    pub async fn invite(
        &self,
        by: String,
        member: Option<String>,
        code_hash: String,
        now: Millis,
    ) -> anyhow::Result<Made> {
        self.db
            .run(move |tx| {
                tx.execute("DELETE FROM invitations WHERE expires_at <= ?1", [now])?;
                if let Some(member) = &member {
                    let disabled = tx
                        .query_row(
                            "SELECT disabled_at IS NOT NULL FROM accounts
                             WHERE id = ?1 AND role = 'member'",
                            [member],
                            |row| row.get::<_, bool>(0),
                        )
                        .optional()?;
                    match disabled {
                        None => return Ok(Made::NoMember),
                        Some(true) => return Ok(Made::Disabled),
                        Some(false) => {}
                    }
                    tx.execute("DELETE FROM invitations WHERE account_id = ?1", [member])?;
                }
                let waiting: i64 =
                    tx.query_row("SELECT count(*) FROM invitations", [], |row| row.get(0))?;
                if waiting >= MOST_INVITATIONS {
                    return Ok(Made::Crowded);
                }
                let lifetime = if member.is_some() {
                    RESET_LIFETIME
                } else {
                    INVITATION_LIFETIME
                };
                let expires_at = now + lifetime;
                let id = tx.query_row(
                    "INSERT INTO invitations (hash, account_id, created_by, created_at, expires_at)
                     VALUES (?1, ?2, ?3, ?4, ?5) RETURNING id",
                    params![code_hash, member, by, now, expires_at],
                    |row| row.get(0),
                )?;
                Ok(Made::Link { id, expires_at })
            })
            .await
    }

    /// Returns whether there was such a link.
    pub async fn cancel_invitation(&self, id: i64) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                let cancelled = tx.execute("DELETE FROM invitations WHERE id = ?1", [id])?;
                Ok(cancelled > 0)
            })
            .await
    }

    /// What a link is for, if it works.
    pub async fn invitation(
        &self,
        code_hash: String,
        now: Millis,
    ) -> anyhow::Result<Option<Joining>> {
        self.db
            .run(move |tx| {
                let found = tx
                    .query_row(
                        "SELECT a.name FROM invitations i
                         LEFT JOIN accounts a ON a.id = i.account_id
                         WHERE i.hash = ?1 AND i.expires_at > ?2
                           AND (i.account_id IS NULL OR a.disabled_at IS NULL)",
                        params![code_hash, now],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional()?;
                Ok(found.map(|name| match name {
                    Some(name) => Joining::Password { name },
                    None => Joining::Account,
                }))
            })
            .await
    }

    /// Uses a link, once. A new member is made with `name`. For a member who forgot the
    /// password, every session ends and every browser is forgotten.
    pub async fn join(
        &self,
        code_hash: String,
        name: String,
        password_hash: String,
        now: Millis,
    ) -> anyhow::Result<Entered> {
        self.db
            .run(move |tx| {
                let found = tx
                    .query_row(
                        "SELECT id, account_id FROM invitations WHERE hash = ?1 AND expires_at > ?2",
                        params![code_hash, now],
                        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
                    )
                    .optional()?;
                let Some((link, member)) = found else {
                    return Ok(Entered::Wrong);
                };
                let account = match member {
                    None => {
                        let taken = tx.query_row(
                            "SELECT EXISTS (SELECT 1 FROM accounts WHERE name = ?1)",
                            [&name],
                            |row| row.get::<_, bool>(0),
                        )?;
                        if taken {
                            return Ok(Entered::Taken);
                        }
                        insert_account(tx, &name, &password_hash, Role::Member, now)?
                    }
                    Some(member) => {
                        let known = tx
                            .query_row(&account_where("id = ?1"), [member], account_row)
                            .optional()?;
                        let Some(mut account) = known.filter(|account| !account.disabled) else {
                            tx.execute("DELETE FROM invitations WHERE id = ?1", [link])?;
                            return Ok(Entered::Wrong);
                        };
                        set_password(tx, &account.id, &password_hash)?;
                        account.password_hash = password_hash;
                        tx.execute("DELETE FROM sessions WHERE account_id = ?1", [&account.id])?;
                        account
                    }
                };
                tx.execute("DELETE FROM invitations WHERE id = ?1", [link])?;
                Ok(Entered::Done(account))
            })
            .await
    }

    pub async fn registration(&self) -> anyhow::Result<Registration> {
        self.db.run(registration).await
    }

    /// Returns false, and changes nothing, when it would open registration on a server that
    /// does not say who runs it.
    pub async fn save_registration(&self, new: Registration) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                if new.open && !legal(tx)?.is_filled() {
                    return Ok(false);
                }
                set(tx, SIGN_UP, if new.open { "1" } else { "0" })?;
                set(tx, MAX_ACCOUNTS, &new.max_accounts.to_string())?;
                Ok(true)
            })
            .await
    }

    pub async fn legal(&self) -> anyhow::Result<Legal> {
        self.db.run(legal).await
    }

    /// Returns false, and changes nothing, when it would empty the notice of a server where
    /// anyone may create an account.
    pub async fn save_legal(&self, new: Legal) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                if !new.is_filled() && registration(tx)?.open {
                    return Ok(false);
                }
                set(tx, PUBLISHER, new.publisher.trim())?;
                set(tx, CONTACT, new.contact.trim())?;
                set(tx, HOST, new.host.trim())?;
                match new.log_days {
                    Some(days) => set(tx, LOG_DAYS, &days.to_string())?,
                    None => clear(tx, LOG_DAYS)?,
                }
                Ok(true)
            })
            .await
    }

    /// Why a stranger cannot have an account of this name, before the password is hashed.
    pub async fn sign_up_refusal(&self, name: String) -> anyhow::Result<Option<SignedUp>> {
        self.db.run(move |tx| sign_up_refusal(tx, &name)).await
    }

    /// Makes the account of a stranger. All is looked at again, in the same transaction.
    pub async fn sign_up(
        &self,
        name: String,
        password_hash: String,
        now: Millis,
    ) -> anyhow::Result<SignedUp> {
        self.db
            .run(move |tx| {
                if let Some(refusal) = sign_up_refusal(tx, &name)? {
                    return Ok(refusal);
                }
                insert_account(tx, &name, &password_hash, Role::Member, now).map(SignedUp::Done)
            })
            .await
    }

    /// Deletes a member with all that belongs to them: sessions, browsers, machines, links and
    /// activity. False for the owner, and when the password changed since it was checked.
    pub async fn delete_account(&self, account: Account) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                let deleted = tx.execute(
                    "DELETE FROM accounts WHERE id = ?1 AND password_hash = ?2 AND role = 'member'",
                    [&account.id, &account.password_hash],
                )?;
                Ok(deleted > 0)
            })
            .await
    }

    /// The same, decided by the owner of the server: no password is asked, and a member who is
    /// disabled can be deleted too. False when there is no such member, which the owner is not.
    pub async fn delete_member(&self, member: String) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                let deleted = tx.execute(
                    "DELETE FROM accounts WHERE id = ?1 AND role = 'member'",
                    [member],
                )?;
                Ok(deleted > 0)
            })
            .await
    }

    pub async fn is_owner(&self, account: String) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM accounts WHERE id = ?1 AND role = 'owner')",
                    [account],
                    |row| row.get(0),
                )
            })
            .await
    }

    /// The counts of the whole server. `online` and `your_address` are not known here.
    pub async fn overview(&self, now: Millis) -> anyhow::Result<Overview> {
        self.db
            .run(move |tx| {
                let count = |sql: &str, day: i64| -> rusqlite::Result<u32> {
                    tx.query_row(sql, [day], |row| row.get(0))
                };
                let today = now.div_euclid(DAY);
                let days = (today - ACTIVITY_DAYS + 1..=today)
                    .map(|day| count("SELECT count(*) FROM activity WHERE day = ?1", day))
                    .collect::<rusqlite::Result<Vec<u32>>>()?;
                let (accounts, disabled, machines) = tx.query_row(
                    "SELECT (SELECT count(*) FROM accounts),
                            (SELECT count(*) FROM accounts WHERE disabled_at IS NOT NULL),
                            (SELECT count(*) FROM machines)",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?;
                Ok(Overview {
                    accounts,
                    disabled,
                    machines,
                    active_today: days.last().copied().unwrap_or_default(),
                    active_month: count(
                        "SELECT count(DISTINCT account_id) FROM activity WHERE day > ?1",
                        today - ACTIVITY_DAYS,
                    )?,
                    days,
                    ..Overview::default()
                })
            })
            .await
    }

    /// Deletes what has had its time: sessions, browsers, links and old activity.
    pub async fn purge(&self, now: Millis) -> anyhow::Result<()> {
        self.db
            .run(move |tx| {
                tx.execute(
                    "DELETE FROM sessions WHERE last_seen_at <= ?1",
                    [now - SESSION_IDLE],
                )?;
                tx.execute(
                    "DELETE FROM browsers WHERE last_used_at <= ?1",
                    [now - BROWSER_IDLE],
                )?;
                tx.execute("DELETE FROM invitations WHERE expires_at <= ?1", [now])?;
                tx.execute(
                    "DELETE FROM activity WHERE day <= ?1",
                    [now.div_euclid(DAY) - ACTIVITY_DAYS],
                )?;
                Ok(())
            })
            .await
    }

    /// Disables a member, or enables one again. Either way no session is left, so an enabled
    /// member signs in again. Disabling also cancels the link that gave a new password. Returns
    /// whether there is such a member: the owner cannot be disabled.
    pub async fn set_disabled(
        &self,
        member: String,
        disabled: bool,
        now: Millis,
    ) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                // Enabling a member who is not disabled signs nobody out.
                tx.execute(
                    "DELETE FROM sessions WHERE account_id =
                     (SELECT id FROM accounts WHERE id = ?1 AND role = 'member'
                      AND (?2 OR disabled_at IS NOT NULL))",
                    params![member, disabled],
                )?;
                let changed = tx.execute(
                    "UPDATE accounts SET disabled_at = CASE WHEN ?2 THEN COALESCE(disabled_at, ?3) END
                     WHERE id = ?1 AND role = 'member'",
                    params![member, disabled, now],
                )?;
                if disabled && changed > 0 {
                    tx.execute("DELETE FROM invitations WHERE account_id = ?1", [&member])?;
                }
                Ok(changed > 0)
            })
            .await
    }

    /// The machines of an account, by name. The database does not know which are online.
    pub async fn machines(&self, account: String) -> anyhow::Result<Vec<Machine>> {
        self.db
            .run(move |tx| {
                let mut rows = tx.prepare(
                    "SELECT id, name, version, added_at, last_seen_at, lower(hex(public_key))
                     FROM machines
                     WHERE account_id = ?1 ORDER BY name COLLATE NOCASE, added_at, id",
                )?;
                let rows = rows.query_map([account], |row| {
                    Ok(Machine {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        version: row.get(2)?,
                        added_at: row.get(3)?,
                        last_seen_at: row.get(4)?,
                        key: row.get(5)?,
                        online: false,
                    })
                })?;
                rows.collect()
            })
            .await
    }

    /// Adds a machine. One whose key the account already has gets its new name and token
    /// instead, whatever the limit.
    pub async fn add_machine(
        &self,
        account: String,
        machine: NewMachine,
        now: Millis,
    ) -> anyhow::Result<Added> {
        self.db
            .run(move |tx| {
                let known: Option<String> = tx
                    .query_row(
                        "UPDATE machines SET name = ?3, token_hash = ?4, version = ?5
                         WHERE account_id = ?1 AND public_key = ?2 RETURNING id",
                        params![
                            account,
                            machine.public_key,
                            machine.name,
                            machine.token_hash,
                            machine.version
                        ],
                        |row| row.get(0),
                    )
                    .optional()?;
                if let Some(id) = known {
                    return Ok(Added::Machine(id));
                }
                let limit = settings(tx)?.machines_per_account;
                let count: u32 = tx.query_row(
                    "SELECT count(*) FROM machines WHERE account_id = ?1",
                    [&account],
                    |row| row.get(0),
                )?;
                if count >= limit {
                    return Ok(Added::Full(limit));
                }
                let id = new_id("mac");
                tx.execute(
                    "INSERT INTO machines (id, account_id, name, public_key, token_hash, version, added_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        id,
                        account,
                        machine.name,
                        machine.public_key,
                        machine.token_hash,
                        machine.version,
                        now
                    ],
                )?;
                Ok(Added::Machine(id))
            })
            .await
    }

    /// Returns whether the account had this machine.
    pub async fn remove_machine(&self, account: String, id: String) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                let removed = tx.execute(
                    "DELETE FROM machines WHERE id = ?1 AND account_id = ?2",
                    [id, account],
                )?;
                Ok(removed > 0)
            })
            .await
    }

    pub async fn has_machine(&self, account: String, id: String) -> anyhow::Result<bool> {
        self.db
            .run(move |tx| {
                tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM machines WHERE id = ?1 AND account_id = ?2)",
                    [id, account],
                    |row| row.get(0),
                )
            })
            .await
    }

    /// The machine that holds a token. Writes nothing.
    pub async fn machine(&self, token_hash: String) -> anyhow::Result<Seen> {
        self.db.run(move |tx| machine_of(tx, &token_hash)).await
    }

    /// The machine that holds a token, seen now.
    pub async fn machine_seen(&self, token_hash: String, now: Millis) -> anyhow::Result<Seen> {
        self.db
            .run(move |tx| {
                let seen = machine_of(tx, &token_hash)?;
                if let Seen::Machine(machine) = &seen {
                    tx.execute(
                        "UPDATE machines SET last_seen_at = ?2 WHERE id = ?1",
                        params![machine.id, now],
                    )?;
                    note_use(tx, &machine.account, now)?;
                }
                Ok(seen)
            })
            .await
    }

    /// Notes the version that a machine says when it connects.
    pub async fn machine_version(&self, id: String, version: String) -> anyhow::Result<()> {
        self.db
            .run(move |tx| {
                tx.execute(
                    "UPDATE machines SET version = ?2 WHERE id = ?1",
                    [id, version],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn settings(&self) -> anyhow::Result<Settings> {
        self.db.run(settings).await
    }

    pub async fn save_settings(&self, settings: Settings) -> anyhow::Result<()> {
        self.db
            .run(move |tx| set(tx, MACHINES, &settings.machines_per_account.to_string()))
            .await
    }

    /// When a backup was put back, if the owner has not been told yet.
    pub async fn restored_at(&self) -> anyhow::Result<Option<Millis>> {
        self.db.run(|tx| number(tx, RESTORED)).await
    }

    pub async fn forget_restore(&self) -> anyhow::Result<()> {
        self.db.run(|tx| clear(tx, RESTORED)).await
    }
}

/// Notes the code of `reset-owner`. Returns whether there is an owner to reset.
pub(crate) fn offer_reset(
    conn: &mut Connection,
    code_hash: &str,
    now: Millis,
) -> rusqlite::Result<bool> {
    let tx = db::begin(conn)?;
    if !has_owner(&tx)? {
        return Ok(false);
    }
    set(&tx, RESET_CODE, code_hash)?;
    set(&tx, RESET_EXPIRES, &(now + RESET_LIFETIME).to_string())?;
    tx.commit()?;
    Ok(true)
}

/// Makes a copy of the database fit to be put back: nobody is signed in, no code works, and
/// the owner will be told.
pub(crate) fn mark_restored(conn: &mut Connection, now: Millis) -> rusqlite::Result<()> {
    let tx = db::begin(conn)?;
    tx.execute("DELETE FROM sessions", [])?;
    tx.execute("DELETE FROM invitations", [])?;
    for key in [SETUP_CODE, RESET_CODE, RESET_EXPIRES] {
        clear(&tx, key)?;
    }
    set(&tx, RESTORED, &now.to_string())?;
    tx.commit()
}

fn machine_of(tx: &Transaction<'_>, token_hash: &str) -> rusqlite::Result<Seen> {
    let found = tx
        .query_row(
            "SELECT m.id, m.account_id, m.name, a.disabled_at IS NOT NULL
             FROM machines m JOIN accounts a ON a.id = m.account_id WHERE m.token_hash = ?1",
            [token_hash],
            |row| {
                let machine = KnownMachine {
                    id: row.get(0)?,
                    account: row.get(1)?,
                    name: row.get(2)?,
                };
                Ok((machine, row.get(3)?))
            },
        )
        .optional()?;
    Ok(match found {
        Some((_, true)) => Seen::Disabled,
        Some((machine, false)) => Seen::Machine(machine),
        None => Seen::Unknown,
    })
}

fn note_use(tx: &Transaction<'_>, account: &str, now: Millis) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE accounts SET last_seen_at = ?2 WHERE id = ?1",
        params![account, now],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO activity (day, account_id) VALUES (?1, ?2)",
        params![now.div_euclid(DAY), account],
    )?;
    Ok(())
}

fn registration(tx: &Transaction<'_>) -> rusqlite::Result<Registration> {
    let most = get(tx, MAX_ACCOUNTS)?.and_then(|value| value.parse().ok());
    Ok(Registration {
        open: get(tx, SIGN_UP)?.as_deref() == Some("1"),
        max_accounts: most.unwrap_or(Registration::default().max_accounts),
    })
}

fn legal(tx: &Transaction<'_>) -> rusqlite::Result<Legal> {
    let text = |key| get(tx, key).map(Option::unwrap_or_default);
    Ok(Legal {
        publisher: text(PUBLISHER)?,
        contact: text(CONTACT)?,
        host: text(HOST)?,
        log_days: get(tx, LOG_DAYS)?.and_then(|value| value.parse().ok()),
    })
}

fn sign_up_refusal(tx: &Transaction<'_>, name: &str) -> rusqlite::Result<Option<SignedUp>> {
    let registration = registration(tx)?;
    if !registration.open || !legal(tx)?.is_filled() || !has_owner(tx)? {
        return Ok(Some(SignedUp::Closed));
    }
    let (accounts, taken): (u32, bool) = tx.query_row(
        "SELECT count(*), EXISTS (SELECT 1 FROM accounts WHERE name = ?1) FROM accounts",
        [name],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(if accounts >= registration.max_accounts {
        Some(SignedUp::Full)
    } else {
        taken.then_some(SignedUp::Taken)
    })
}

fn has_owner(tx: &Transaction<'_>) -> rusqlite::Result<bool> {
    tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM accounts WHERE role = 'owner')",
        [],
        |row| row.get(0),
    )
}

fn is_setup_code(tx: &Transaction<'_>, code_hash: &str) -> rusqlite::Result<bool> {
    Ok(get(tx, SETUP_CODE)?.as_deref() == Some(code_hash) && !has_owner(tx)?)
}

fn is_reset_code(tx: &Transaction<'_>, code_hash: &str, now: Millis) -> rusqlite::Result<bool> {
    let expires = number(tx, RESET_EXPIRES)?.unwrap_or(0);
    Ok(get(tx, RESET_CODE)?.as_deref() == Some(code_hash) && now < expires)
}

fn insert_account(
    tx: &Transaction<'_>,
    name: &str,
    password_hash: &str,
    role: Role,
    now: Millis,
) -> rusqlite::Result<Account> {
    let account = Account {
        id: new_id("acc"),
        name: name.to_owned(),
        role,
        password_hash: password_hash.to_owned(),
        disabled: false,
    };
    tx.execute(
        "INSERT INTO accounts (id, name, password_hash, role, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![account.id, name, password_hash, role_name(role), now],
    )?;
    Ok(account)
}

/// Whether an account still has this password, and may sign in.
fn is_current(tx: &Transaction<'_>, account: &Account) -> rusqlite::Result<bool> {
    tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM accounts
                        WHERE id = ?1 AND password_hash = ?2 AND disabled_at IS NULL)",
        [&account.id, &account.password_hash],
        |row| row.get(0),
    )
}

/// A new password makes every browser a stranger: one of them may have been the reason.
fn set_password(tx: &Transaction<'_>, account: &str, hash: &str) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE accounts SET password_hash = ?1 WHERE id = ?2",
        [hash, account],
    )?;
    tx.execute("DELETE FROM browsers WHERE account_id = ?1", [account])?;
    Ok(())
}

fn know_browser(
    tx: &Transaction<'_>,
    hash: &str,
    account: &str,
    now: Millis,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO browsers (token_hash, account_id, last_used_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (token_hash) DO UPDATE SET account_id = ?2, last_used_at = ?3",
        params![hash, account, now],
    )?;
    Ok(())
}

fn account_where(condition: &str) -> String {
    format!("SELECT id, name, role, password_hash, disabled_at FROM accounts WHERE {condition}")
}

fn account_row(row: &Row<'_>) -> rusqlite::Result<Account> {
    Ok(Account {
        id: row.get(0)?,
        name: row.get(1)?,
        role: role_of(&row.get::<_, String>(2)?),
        password_hash: row.get(3)?,
        disabled: row.get::<_, Option<Millis>>(4)?.is_some(),
    })
}

fn role_of(name: &str) -> Role {
    if name == role_name(Role::Owner) {
        Role::Owner
    } else {
        Role::Member
    }
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Owner => "owner",
        Role::Member => "member",
    }
}

fn settings(tx: &Transaction<'_>) -> rusqlite::Result<Settings> {
    let default = Settings::default();
    let machines = get(tx, MACHINES)?.and_then(|value| value.parse().ok());
    Ok(Settings {
        machines_per_account: machines.unwrap_or(default.machines_per_account),
    })
}

fn get(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<Option<String>> {
    tx.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
}

fn number(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<Option<Millis>> {
    Ok(get(tx, key)?.and_then(|value| value.parse().ok()))
}

fn set(tx: &Transaction<'_>, key: &str, value: &str) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = ?2",
        [key, value],
    )?;
    Ok(())
}

fn clear(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM settings WHERE key = ?1", [key])?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    impl Store {
        pub async fn add_member(&self, name: &str, password_hash: &str) -> Account {
            let (name, hash) = (name.to_owned(), password_hash.to_owned());
            self.db
                .run(move |tx| insert_account(tx, &name, &hash, Role::Member, 0))
                .await
                .unwrap()
        }
    }

    /// A machine whose key is this byte, repeated.
    pub fn machine(name: &str, key: u8) -> NewMachine {
        NewMachine {
            name: name.into(),
            public_key: vec![key; 32],
            token_hash: new_id("token"),
            version: "0.1.0".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::machine, *};

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("a.sqlite")).unwrap();
        (dir, store)
    }

    fn session(token: &str, browser: &str) -> NewSession {
        NewSession {
            token_hash: token.into(),
            browser_hash: browser.into(),
            name: "Firefox on Linux".into(),
            replaces: [None, None],
        }
    }

    async fn owner(store: &Store) -> Account {
        assert!(store.offer_setup("setup".into()).await.unwrap());
        let made = store.create_owner("setup".into(), "ada".into(), "hash".into(), 0);
        made.await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn a_link_works_until_the_moment_it_expires() {
        let (_dir, store) = store();
        let ada = owner(&store).await;
        let made = store
            .invite(ada.id.clone(), None, "h".into(), 100)
            .await
            .unwrap();
        let Made::Link { expires_at, .. } = made else {
            panic!("{made:?}");
        };
        assert_eq!(expires_at, 100 + INVITATION_LIFETIME);
        let look = |at| store.invitation("h".into(), at);
        assert!(look(expires_at - 1).await.unwrap().is_some());
        assert!(look(expires_at).await.unwrap().is_none());
        let join = |at| store.join("h".into(), "bob".into(), "hash".into(), at);
        assert!(matches!(join(expires_at).await.unwrap(), Entered::Wrong));
        assert!(matches!(
            join(expires_at - 1).await.unwrap(),
            Entered::Done(_)
        ));
        assert!(matches!(
            join(expires_at - 1).await.unwrap(),
            Entered::Wrong
        ));
        assert_eq!(store.members(0).await.unwrap().members.len(), 2);
    }

    #[tokio::test]
    async fn two_people_with_one_link_make_one_member() {
        let (_dir, store) = store();
        let ada = owner(&store).await;
        store.invite(ada.id, None, "h".into(), 0).await.unwrap();
        let join = |name: &str| store.join("h".into(), name.into(), "hash".into(), 1);
        let (bob, eve) = tokio::join!(join("bob"), join("eve"));
        let done = [bob.unwrap(), eve.unwrap()];
        let made = done
            .iter()
            .filter(|joined| matches!(joined, Entered::Done(_)));
        assert_eq!(made.count(), 1);
        assert_eq!(store.members(1).await.unwrap().members.len(), 2);
    }

    #[tokio::test]
    async fn a_new_link_for_a_member_replaces_the_old_and_lasts_an_hour() {
        let (_dir, store) = store();
        let ada = owner(&store).await;
        let bob = store.add_member("bob", "old").await;
        let invite =
            |hash: &str| store.invite(ada.id.clone(), Some(bob.id.clone()), hash.into(), 5);
        invite("one").await.unwrap();
        let second = invite("two").await.unwrap();
        assert!(
            matches!(second, Made::Link { expires_at, .. } if expires_at == 5 + RESET_LIFETIME)
        );
        assert!(store.invitation("one".into(), 6).await.unwrap().is_none());
        let name = Joining::Password { name: "bob".into() };
        assert_eq!(store.invitation("two".into(), 6).await.unwrap(), Some(name));
        assert_eq!(store.members(6).await.unwrap().invitations.len(), 1);
        // The owner is not a member to reset.
        let own = store.invite(ada.id.clone(), Some(ada.id), "three".into(), 5);
        assert_eq!(own.await.unwrap(), Made::NoMember);
    }

    #[tokio::test]
    async fn a_new_password_through_a_link_ends_the_sessions() {
        let (_dir, store) = store();
        let ada = owner(&store).await;
        let bob = store.add_member("bob", "old").await;
        let add = store.add_session(bob.clone(), session("t", "b"), 0);
        add.await.unwrap();
        store
            .invite(ada.id, Some(bob.id.clone()), "h".into(), 0)
            .await
            .unwrap();
        let join = store.join("h".into(), String::new(), "new".into(), 1);
        let Entered::Done(account) = join.await.unwrap() else {
            panic!("the link did not work");
        };
        assert_eq!(account.id, bob.id);
        assert!(store.visit("t".into(), 2).await.unwrap().is_none());
        assert_eq!(account.password_hash, "new");
        let known = store.account_by_name("bob".into()).await.unwrap().unwrap();
        assert_eq!(known.password_hash, "new");
        assert!(
            store
                .browser_account("b".into(), 2)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn links_are_at_most_twenty_and_a_disabled_member_has_none() {
        let (_dir, store) = store();
        let ada = owner(&store).await;
        for index in 0..MOST_INVITATIONS {
            let hash = format!("h{index}");
            let made = store.invite(ada.id.clone(), None, hash, 0).await.unwrap();
            assert!(matches!(made, Made::Link { .. }));
        }
        let more = store.invite(ada.id.clone(), None, "more".into(), 0);
        assert_eq!(more.await.unwrap(), Made::Crowded);
        // Links that expired make room.
        let later = store.invite(ada.id.clone(), None, "later".into(), INVITATION_LIFETIME);
        assert!(matches!(later.await.unwrap(), Made::Link { .. }));

        let bob = store.add_member("bob", "hash").await;
        assert!(store.set_disabled(bob.id.clone(), true, 7).await.unwrap());
        let reset = store.invite(ada.id.clone(), Some(bob.id.clone()), "r".into(), 7);
        assert_eq!(reset.await.unwrap(), Made::Disabled);
        assert!(!store.set_disabled(ada.id, true, 7).await.unwrap());
        assert!(store.set_disabled(bob.id.clone(), false, 8).await.unwrap());
        let account = store.account_by_name("bob".into()).await.unwrap().unwrap();
        assert!(!account.disabled);
    }

    #[tokio::test]
    async fn a_restored_copy_has_no_links() {
        let (dir, store) = store();
        let ada = owner(&store).await;
        store.invite(ada.id, None, "h".into(), 0).await.unwrap();
        drop(store);
        let mut conn = db::connect(&dir.path().join("a.sqlite")).unwrap();
        mark_restored(&mut conn, 1).unwrap();
        drop(conn);
        let store = Store::open(&dir.path().join("a.sqlite")).unwrap();
        assert!(store.invitation("h".into(), 2).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn two_people_with_the_setup_code_make_one_owner() {
        let (_dir, store) = store();
        assert!(store.offer_setup("old".into()).await.unwrap());
        assert!(store.offer_setup("code".into()).await.unwrap());
        let make =
            |code: &str, name: &str| store.create_owner(code.into(), name.into(), "hash".into(), 1);
        assert!(make("old", "eve").await.unwrap().is_none());
        let (ada, bob) = tokio::join!(make("code", "ada"), make("code", "bob"));
        assert_eq!(ada.unwrap().unwrap().role, Role::Owner);
        assert!(bob.unwrap().is_none());
        assert!(!store.offer_setup("again".into()).await.unwrap());
        assert!(!store.setup_code_is("code".into()).await.unwrap());
        assert!(!store.setup_code_is("again".into()).await.unwrap());
        // Names differ by more than their case.
        let found = store.account_by_name("ADA".into()).await.unwrap();
        assert_eq!(found.unwrap().name, "ada");
    }

    #[tokio::test]
    async fn sessions_end_when_nobody_uses_them() {
        let (_dir, store) = store();
        let ada = store.add_member("ada", "hash").await;
        store
            .add_session(ada.clone(), session("t", "b"), 0)
            .await
            .unwrap();
        let visit = async |now| store.visit("t".into(), now).await.unwrap();
        assert_eq!(visit(SESSION_IDLE - 1).await.unwrap().account.name, "ada");
        // That visit counted as a use.
        assert!(visit(2 * SESSION_IDLE - 2).await.is_some());
        assert!(visit(3 * SESSION_IDLE - 2).await.is_none());
        let listed = async |now| store.sessions(ada.id.clone(), 0, now).await.unwrap().len();
        assert_eq!(listed(2 * SESSION_IDLE).await, 1);
        assert_eq!(listed(3 * SESSION_IDLE - 2).await, 0);
        let known = async |now| store.browser_account("b".into(), now).await.unwrap();
        assert_eq!(known(BROWSER_IDLE - 1).await, Some(ada.id.clone()));
        assert_eq!(known(BROWSER_IDLE).await, None);
    }

    #[tokio::test]
    async fn a_disabled_account_has_no_session() {
        let (_dir, store) = store();
        let ada = store.add_member("ada", "hash").await;
        let add = store.add_session(ada.clone(), session("t", "b"), 0);
        add.await.unwrap();
        store.set_disabled(ada.id.clone(), true, 1).await.unwrap();
        assert!(store.visit("t".into(), 1).await.unwrap().is_none());
        assert!(
            store
                .account_by_name("ada".into())
                .await
                .unwrap()
                .unwrap()
                .disabled
        );
    }

    #[tokio::test]
    async fn a_sign_in_that_began_before_a_change_gives_no_session() {
        let (_dir, store) = store();
        let ada = owner(&store).await;
        let bob = store.add_member("bob", "old").await;
        let sign_in = async |account: &Account, token: &str| {
            let new = session(token, &format!("b{token}"));
            store.add_session(account.clone(), new, 1).await.unwrap()
        };
        let opened = Opened::Session {
            replaced: Vec::new(),
        };
        assert_eq!(sign_in(&bob, "1").await, opened.clone());

        // Disabled, and enabled again.
        let disable = async |disabled| {
            let done = store.set_disabled(bob.id.clone(), disabled, 1).await;
            assert!(done.unwrap());
        };
        disable(true).await;
        assert_eq!(sign_in(&bob, "2").await, Opened::Stale);
        disable(false).await;
        for token in ["1", "2"] {
            assert!(store.visit(token.into(), 1).await.unwrap().is_none());
        }
        assert_eq!(sign_in(&bob, "3").await, opened.clone());
        disable(false).await;
        assert!(store.visit("3".into(), 1).await.unwrap().is_some());

        // A new password through a link, whose own session works.
        let member = Some(bob.id.clone());
        let invite = store.invite(ada.id.clone(), member, "h".into(), 1);
        invite.await.unwrap();
        let join = store.join("h".into(), String::new(), "new".into(), 1);
        let Entered::Done(fresh) = join.await.unwrap() else {
            panic!("the link did not work");
        };
        assert_eq!(sign_in(&bob, "4").await, Opened::Stale);
        assert!(
            store
                .browser_account("b4".into(), 1)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(sign_in(&fresh, "5").await, opened);
    }

    #[tokio::test]
    async fn a_new_password_signs_the_others_out() {
        let (_dir, store) = store();
        let ada = store.add_member("ada", "hash").await;
        for (token, browser) in [("t1", "b1"), ("t2", "b2")] {
            let add = store.add_session(ada.clone(), session(token, browser), 0);
            add.await.unwrap();
        }
        let visit = store.visit("t1".into(), 1).await.unwrap().unwrap();
        let stolen = store.visit("t2".into(), 1).await.unwrap().unwrap();
        let change = |visit: &Visit, new: &str| {
            store.change_password(visit.clone(), new.into(), Some("b1".into()), 1)
        };
        assert!(change(&visit, "new").await.unwrap());
        // Both were under way with the old password.
        assert!(!change(&stolen, "theirs").await.unwrap());
        assert!(!change(&visit, "again").await.unwrap());
        let known = store.account_by_name("ada".into()).await.unwrap().unwrap();
        assert_eq!(known.password_hash, "new");
        assert!(store.visit("t1".into(), 1).await.unwrap().is_some());
        assert!(store.visit("t2".into(), 1).await.unwrap().is_none());
        assert!(
            store
                .browser_account("b1".into(), 1)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            store
                .browser_account("b2".into(), 1)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn machines_stop_at_the_limit_and_come_back_as_themselves() {
        let (_dir, store) = store();
        let ada = store.add_member("ada", "hash").await.id;
        let bob = store.add_member("bob", "hash").await.id;
        let two = Settings {
            machines_per_account: 2,
        };
        store.save_settings(two).await.unwrap();
        assert_eq!(store.settings().await.unwrap(), two);
        let add = async |account: &str, name, key| {
            let add = store.add_machine(account.into(), machine(name, key), 5);
            add.await.unwrap()
        };
        let desk = add(&ada, "desk", 1).await;
        add(&ada, "attic", 2).await;
        assert_eq!(add(&ada, "cave", 3).await, Added::Full(2));
        assert_eq!(add(&ada, "desk again", 1).await, desk);
        // The same machine in another account is another entry.
        assert_ne!(add(&bob, "desk", 1).await, desk);

        let names = async |account: &str| -> Vec<String> {
            let machines = store.machines(account.into()).await.unwrap();
            machines.into_iter().map(|machine| machine.name).collect()
        };
        assert_eq!(names(&ada).await, ["attic", "desk again"]);
        let Added::Machine(desk) = desk else {
            unreachable!()
        };
        let remove = async |account: &str| {
            let remove = store.remove_machine(account.into(), desk.clone());
            remove.await.unwrap()
        };
        assert!(!remove(&bob).await);
        assert_eq!(names(&ada).await.len(), 2);
        assert!(remove(&ada).await && !remove(&ada).await);
        assert_eq!(names(&bob).await, ["desk"]);
    }
}
