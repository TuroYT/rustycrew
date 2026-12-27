//! Accounts that strangers create and delete when the owner allows it, and what the owner sees
//! and decides about the whole server.

use super::{
    BROWSER, Failure, Owner, Reply, SESSION, Shared, SignedIn, Visitor, body, busy,
    entry::{self, Form},
    too_many,
};
use crate::{address, limits::Key, store::SignedUp, util::now};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{AppendHeaders, IntoResponse, Response},
};
use rustycrew_connect_api::{
    DeleteAccount, Legal, MAX_PASSWORD_BYTES, Overview, Registration, Role, SignUp, check_name,
    check_password,
};
use rustycrew_proto::ErrorCode;

fn refused(why: SignedUp) -> Failure {
    let (status, message) = match why {
        SignedUp::Full => (
            StatusCode::CONFLICT,
            "This server has no room for new accounts.",
        ),
        SignedUp::Taken => (StatusCode::CONFLICT, "This name is taken. Choose another."),
        SignedUp::Closed | SignedUp::Done(_) => (
            StatusCode::FORBIDDEN,
            "This server does not take new accounts. Ask its owner for a link.",
        ),
    };
    Failure::new(status, ErrorCode::Conflict, message)
}

/// Every try counts, also one that fails: that is what makes accounts and names slow to get.
pub(super) async fn sign_up(
    State(app): State<Shared>,
    visitor: Visitor,
    headers: HeaderMap,
    form: Form<SignUp>,
) -> Reply<Response> {
    let form = body(form)?;
    check_name(&form.name).map_err(Failure::invalid)?;
    check_password(&form.password).map_err(Failure::invalid)?;
    // A server by invitation says so without counting anything.
    if !app.store.registration().await?.open {
        return Err(refused(SignedUp::Closed));
    }
    let keys = [
        Key::SignUp(address::household(visitor.0)),
        Key::SignUpNetwork(address::network(visitor.0)),
        Key::SignUps,
    ];
    app.limits.take(&keys, now()).map_err(too_many)?;
    if let Some(why) = app.store.sign_up_refusal(form.name.clone()).await? {
        return Err(refused(why));
    }
    let hash = app.passwords.hash_of_stranger(form.password).await;
    let hash = hash.map_err(busy)??;
    let account = match app.store.sign_up(form.name, hash, now()).await? {
        SignedUp::Done(account) => account,
        why => return Err(refused(why)),
    };
    tracing::info!(account = account.name, address = %visitor, "an account was created");
    entry::open(&app, account, &form.browser, &headers).await
}

/// A member leaves. All that is theirs goes with the account.
pub(super) async fn delete(
    State(app): State<Shared>,
    SignedIn(visit): SignedIn,
    form: Form<DeleteAccount>,
) -> Reply<Response> {
    let form = body(form)?;
    if visit.account.role == Role::Owner {
        return Err(Failure::forbidden(
            "The account of the owner cannot be deleted: the server would have none.",
        ));
    }
    let keys = [Key::Session(visit.session)];
    app.limits.take(&keys, now()).map_err(too_many)?;
    let short = form.password.len() <= MAX_PASSWORD_BYTES;
    let password = if short { form.password } else { String::new() };
    let known = Some(visit.account.password_hash.clone());
    let right = app.passwords.verify(password, known).await.map_err(busy)?;
    if !(right && short) {
        return Err(Failure::forbidden("The password is wrong."));
    }
    app.limits.give_back(&keys);
    let (id, name) = (visit.account.id.clone(), visit.account.name.clone());
    if !app.store.delete_account(visit.account).await? {
        return Err(Failure::forbidden("The password is wrong."));
    }
    app.relay.end(|account, _| account == id);
    tracing::info!(account = name, "an account was deleted by its member");
    let gone = [SESSION, BROWSER].map(|name| entry::set_cookie(name, "", 0));
    Ok((StatusCode::NO_CONTENT, AppendHeaders(gone)).into_response())
}

pub(super) async fn overview(
    State(app): State<Shared>,
    _: Owner,
    visitor: Visitor,
) -> Reply<Json<Overview>> {
    let mut overview = app.store.overview(now()).await?;
    overview.online = app.relay.machines_online();
    overview.your_address = visitor.to_string();
    Ok(Json(overview))
}

pub(super) async fn registration(State(app): State<Shared>, _: Owner) -> Reply<Json<Registration>> {
    Ok(Json(app.store.registration().await?))
}

const NOTICE_FIRST: &str =
    "Fill in the publisher and the contact of the legal notice first: registration needs both.";

pub(super) async fn save_registration(
    State(app): State<Shared>,
    _: Owner,
    form: Form<Registration>,
) -> Reply<StatusCode> {
    let new = body(form)?;
    new.check().map_err(Failure::invalid)?;
    if !app.store.save_registration(new).await? {
        return Err(Failure::invalid(NOTICE_FIRST));
    }
    tracing::info!(open = new.open, most = new.max_accounts, "registration");
    Ok(StatusCode::NO_CONTENT)
}

/// What is saved, also while it is not enough to be shown to visitors.
pub(super) async fn legal(State(app): State<Shared>, _: Owner) -> Reply<Json<Legal>> {
    Ok(Json(app.store.legal().await?))
}

pub(super) async fn save_legal(
    State(app): State<Shared>,
    _: Owner,
    form: Form<Legal>,
) -> Reply<StatusCode> {
    let new = body(form)?;
    new.check().map_err(Failure::invalid)?;
    if !app.store.save_legal(new).await? {
        return Err(Failure::invalid(
            "Anyone can create an account here: close registration before you remove the publisher or the contact.",
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}
