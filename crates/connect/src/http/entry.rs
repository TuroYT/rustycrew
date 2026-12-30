//! Coming in and going out: setup, sign-in, passwords, sessions.

use super::{
    BROWSER, Failure, Reply, SESSION, Shared, SignedIn, Visitor, body, busy, cookie_digest,
    too_many,
};
use crate::{
    address, codes,
    limits::Key,
    relay::Party,
    store::{Account, BROWSER_IDLE, NewSession, Opened, SESSION_IDLE, Visit},
    util::{digest, now, random_token},
};
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    response::{AppendHeaders, IntoResponse, Response},
};
use rustycrew_connect_api::{
    ChangePassword, MAX_PASSWORD_BYTES, Me, Millis, Reset, Role, SetUp, SignIn, State as Entry,
    check_name, check_password, link::plain,
};

const MAX_BROWSER_NAME: usize = 64;
const WRONG_CODE: &str = "This code is wrong or no longer valid. Look for the newest one.";
const WRONG_PASSWORD: &str = "The password is wrong.";

pub(super) type Form<T> = Result<Json<T>, JsonRejection>;

/// The session that these cookies open.
pub async fn visit(app: &Shared, headers: &HeaderMap) -> anyhow::Result<Option<Visit>> {
    match cookie_digest(headers, SESSION) {
        Some(token) => app.store.visit(token, now()).await,
        None => Ok(None),
    }
}

pub(super) fn set_cookie(name: &str, value: &str, lasts: Millis) -> (header::HeaderName, String) {
    let seconds = lasts / 1000;
    let cookie =
        format!("{name}={value}; Path=/; Max-Age={seconds}; HttpOnly; Secure; SameSite=Strict");
    (header::SET_COOKIE, cookie)
}

pub async fn state(State(app): State<Shared>, headers: HeaderMap) -> Reply<Response> {
    let Some(visit) = visit(&app, &headers).await? else {
        let state = if app.store.has_owner().await? {
            Entry::SignIn
        } else {
            Entry::Setup
        };
        return Ok(Json(state).into_response());
    };
    let restored_at = match visit.account.role {
        Role::Owner => app.store.restored_at().await?,
        Role::Member => None,
    };
    let state = Entry::SignedIn(Me {
        name: visit.account.name,
        role: visit.account.role,
        version: env!("CARGO_PKG_VERSION").into(),
        restored_at,
    });
    // The browser would drop the cookie of a session that the server keeps alive.
    let token = super::cookie(&headers, SESSION).unwrap_or_default();
    let cookie = set_cookie(SESSION, token, SESSION_IDLE);
    Ok((AppendHeaders([cookie]), Json(state)).into_response())
}

pub async fn set_up(
    State(app): State<Shared>,
    visitor: Visitor,
    headers: HeaderMap,
    form: Form<SetUp>,
) -> Reply<Response> {
    let form = body(form)?;
    check_name(&form.name).map_err(Failure::invalid)?;
    check_password(&form.password).map_err(Failure::invalid)?;
    if app.store.has_owner().await? {
        return Err(Failure::forbidden(
            "This server has an owner already. Reload the page to sign in.",
        ));
    }
    let code = codes::hash(&form.code);
    guess(&app, &visitor, app.store.setup_code_is(code.clone())).await?;
    let hash = app.passwords.hash(form.password).await.map_err(busy)??;
    let owner = app.store.create_owner(code, form.name, hash, now()).await?;
    let owner = owner.ok_or_else(|| Failure::forbidden(WRONG_CODE))?;
    tracing::info!(account = owner.name, address = %visitor, "the owner was created");
    open(&app, owner, &form.browser, &headers).await
}

pub async fn reset(
    State(app): State<Shared>,
    visitor: Visitor,
    headers: HeaderMap,
    form: Form<Reset>,
) -> Reply<Response> {
    let form = body(form)?;
    check_password(&form.password).map_err(Failure::invalid)?;
    let code = codes::hash(&form.code);
    guess(&app, &visitor, app.store.reset_code_is(code.clone(), now())).await?;
    let hash = app.passwords.hash(form.password).await.map_err(busy)??;
    let owner = app.store.reset_owner(code, hash, now()).await?;
    let owner = owner.ok_or_else(|| Failure::forbidden(WRONG_CODE))?;
    end_clients(&app, &owner.id, None);
    tracing::info!(account = owner.name, address = %visitor, "the owner has a new password");
    open(&app, owner, &form.browser, &headers).await
}

/// Closes the sockets of every session of an account, but one.
pub(super) fn end_clients(app: &Shared, account: &str, keep: Option<i64>) {
    app.relay.end(|of, party| {
        let ended = |session| Some(session) != keep;
        of == account && matches!(party, Party::Client { session } if ended(*session))
    });
}

/// Checks a code, as often as this address may.
async fn guess(
    app: &Shared,
    visitor: &Visitor,
    right: impl Future<Output = anyhow::Result<bool>>,
) -> Reply<()> {
    let keys = [visitor.key()];
    app.limits.take(&keys, now()).map_err(too_many)?;
    if !right.await? {
        tracing::warn!(address = %visitor, "wrong code");
        return Err(Failure::forbidden(WRONG_CODE));
    }
    app.limits.give_back(&keys);
    Ok(())
}

pub async fn sign_in(
    State(app): State<Shared>,
    visitor: Visitor,
    headers: HeaderMap,
    form: Form<SignIn>,
) -> Reply<Response> {
    let form = body(form)?;
    // Such a name cannot exist, and must not fill the memory of the limits.
    let account = match check_name(&form.name) {
        Ok(()) => app.store.account_by_name(form.name.clone()).await?,
        Err(_) => None,
    };
    let keys = sign_in_keys(&app, &visitor, &headers, &form.name, account.as_ref()).await?;
    app.limits.take(&keys, now()).map_err(too_many)?;
    let hash = account
        .as_ref()
        .map(|account| account.password_hash.clone());
    let right = check(&app, &keys, form.password, hash).await?;
    let Some(account) = account.filter(|_| right) else {
        tracing::warn!(address = %visitor, "sign-in refused");
        return Err(wrong_entry());
    };
    if account.disabled {
        return Err(Failure::forbidden(
            "The owner of this server disabled this account.",
        ));
    }
    let name = account.name.clone();
    let opened = open(&app, account, &form.browser, &headers).await?;
    tracing::info!(account = name, address = %visitor, "signed in");
    Ok(opened)
}

fn wrong_entry() -> Failure {
    Failure::new(
        StatusCode::UNAUTHORIZED,
        rustycrew_proto::ErrorCode::Forbidden,
        "The name or the password is wrong.",
    )
}

/// What a try to sign in is counted against.
async fn sign_in_keys(
    app: &Shared,
    visitor: &Visitor,
    headers: &HeaderMap,
    name: &str,
    account: Option<&Account>,
) -> Reply<Vec<Key>> {
    if let (Some(browser), Some(account)) = (cookie_digest(headers, BROWSER), account) {
        let known = app.store.browser_account(browser.clone(), now()).await?;
        if known.as_ref() == Some(&account.id) {
            return Ok(vec![Key::Browser(browser)]);
        }
    }
    let network = Key::SignInNetwork(address::network(visitor.0));
    let mut keys = vec![visitor.key(), network];
    if check_name(name).is_ok() {
        keys.push(Key::Name(name.to_ascii_lowercase()));
    }
    Ok(keys)
}

/// Compares a password. A try that was right, or that could not be made, is given back.
async fn check(app: &Shared, keys: &[Key], password: String, hash: Option<String>) -> Reply<bool> {
    let short = password.len() <= MAX_PASSWORD_BYTES;
    let password = if short { password } else { String::new() };
    let is_known = matches!(keys, [Key::Browser(_) | Key::Session(_)]);
    let result = if is_known {
        app.passwords.verify(password, hash).await
    } else {
        app.passwords.verify_of_newcomer(password, hash).await
    };
    if !matches!(result, Ok(false)) {
        app.limits.give_back(keys);
    }
    result.map(|right| right && short).map_err(busy)
}

/// Signs the browser in, in place of the session it had. `account` has the password that was
/// checked, or just stored.
pub(super) async fn open(
    app: &Shared,
    account: Account,
    browser_name: &str,
    headers: &HeaderMap,
) -> Reply<Response> {
    let (session, browser) = (random_token(), random_token());
    let new = NewSession {
        token_hash: digest(&session),
        browser_hash: digest(&browser),
        name: clean_name(browser_name),
        replaces: [
            cookie_digest(headers, SESSION),
            cookie_digest(headers, BROWSER),
        ],
    };
    match app.store.add_session(account, new, now()).await? {
        Opened::Stale => return Err(wrong_entry()),
        Opened::Session { replaced } => {
            for replaced in replaced {
                app.relay.end_session(replaced);
            }
        }
    }
    let cookies = [
        set_cookie(SESSION, &session, SESSION_IDLE),
        set_cookie(BROWSER, &browser, BROWSER_IDLE),
    ];
    Ok((StatusCode::NO_CONTENT, AppendHeaders(cookies)).into_response())
}

pub fn clean_name(name: &str) -> String {
    match plain(name, MAX_BROWSER_NAME) {
        name if name.is_empty() => "Unnamed browser".into(),
        name => name,
    }
}

pub async fn sign_out(State(app): State<Shared>, headers: HeaderMap) -> Reply<Response> {
    if let Some(visit) = visit(&app, &headers).await? {
        app.store
            .end_session(visit.account.id, visit.session)
            .await?;
        app.relay.end_session(visit.session);
    }
    let gone = AppendHeaders([set_cookie(SESSION, "", 0)]);
    Ok((StatusCode::NO_CONTENT, gone).into_response())
}

pub async fn change_password(
    State(app): State<Shared>,
    SignedIn(visit): SignedIn,
    headers: HeaderMap,
    form: Form<ChangePassword>,
) -> Reply<StatusCode> {
    let form = body(form)?;
    check_password(&form.new).map_err(Failure::invalid)?;
    let keys = [Key::Session(visit.session)];
    app.limits.take(&keys, now()).map_err(too_many)?;
    let known = Some(visit.account.password_hash.clone());
    if !check(&app, &keys, form.current, known).await? {
        return Err(Failure::forbidden(WRONG_PASSWORD));
    }
    let hash = app.passwords.hash(form.new).await.map_err(busy)??;
    let browser = cookie_digest(&headers, BROWSER);
    let (account, session) = (visit.account.clone(), visit.session);
    let change = app.store.change_password(visit, hash, browser, now());
    // Someone was faster with another password, such as the owner's link for a new one.
    if !change.await? {
        return Err(Failure::forbidden(WRONG_PASSWORD));
    }
    tracing::info!(account = account.name, "password changed");
    end_clients(&app, &account.id, Some(session));
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_names_are_short_and_printable() {
        assert_eq!(clean_name(" Firefox\n on\u{7} Linux "), "Firefox on Linux");
        assert_eq!(clean_name("\t\n"), "Unnamed browser");
        assert_eq!(clean_name(&"é".repeat(65)), "é".repeat(64));
    }
}
