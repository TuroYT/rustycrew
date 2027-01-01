//! The owner's people: links that make a member or give one a new password, the switch that
//! disables a member, and deleting one. Also the page where a link is used.

use super::{
    Failure, Owner, Reply, Shared, Visitor, body,
    entry::{self, Form},
    found, too_many,
};
use crate::{
    codes,
    store::{Entered, MOST_INVITATIONS, Made},
    util::now,
};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use rustycrew_connect_api::{
    Disable, Invite, Invited, Join, Joining, Look, Members, check_name, check_password,
};

const WRONG_LINK: &str = "This link does not work. It was used, it expired, or the owner cancelled it. Ask the owner of this server for a new one.";

pub(super) async fn list(State(app): State<Shared>, _: Owner) -> Reply<Json<Members>> {
    Ok(Json(app.store.members(now()).await?))
}

pub(super) async fn invite(
    State(app): State<Shared>,
    Owner(visit): Owner,
    form: Form<Invite>,
) -> Reply<Json<Invited>> {
    let Invite { member } = body(form)?;
    let code = codes::new();
    let made = app
        .store
        .invite(visit.account.id, member.clone(), codes::hash(&code), now())
        .await?;
    match made {
        Made::Link { expires_at, .. } => {
            tracing::info!(member, "a link was made");
            Ok(Json(Invited { code, expires_at }))
        }
        Made::NoMember => Err(Failure::not_found()),
        Made::Disabled => Err(Failure::new(
            StatusCode::CONFLICT,
            rustycrew_proto::ErrorCode::Conflict,
            "This member is disabled. Enable the account first.",
        )),
        Made::Crowded => Err(Failure::new(
            StatusCode::CONFLICT,
            rustycrew_proto::ErrorCode::Conflict,
            format!("{MOST_INVITATIONS} links wait to be used. Cancel one first."),
        )),
    }
}

pub(super) async fn cancel(
    State(app): State<Shared>,
    _: Owner,
    Path(id): Path<i64>,
) -> Reply<StatusCode> {
    found(app.store.cancel_invitation(id).await?)
}

/// Disabling cuts everything of the member at once: sessions, circuits, and the sockets of its
/// machines. Enabling only lets the member sign in again.
pub(super) async fn disable(
    State(app): State<Shared>,
    _: Owner,
    Path(id): Path<String>,
    form: Form<Disable>,
) -> Reply<StatusCode> {
    let Disable { disabled } = body(form)?;
    let changed = app.store.set_disabled(id.clone(), disabled, now()).await?;
    if changed && disabled {
        app.relay.disable(&id);
    }
    if changed {
        tracing::info!(member = id, disabled, "a member was switched");
    }
    found(changed)
}

/// Deletes a member and all that belongs to them, also while they use it. The name is free again.
pub(super) async fn delete(
    State(app): State<Shared>,
    _: Owner,
    Path(id): Path<String>,
) -> Reply<StatusCode> {
    let deleted = app.store.delete_member(id.clone()).await?;
    if deleted {
        app.relay.end(|account, _| account == id);
        tracing::info!(member = id, "a member was deleted by the owner");
    }
    found(deleted)
}

/// What a link is for, once the person has opened it.
pub(super) async fn look(
    State(app): State<Shared>,
    visitor: Visitor,
    form: Form<Look>,
) -> Reply<Json<Joining>> {
    let Look { code } = body(form)?;
    Ok(Json(find(&app, &visitor, &code).await?))
}

/// The link of a code, as often as this address may try one.
async fn find(app: &Shared, visitor: &Visitor, code: &str) -> Reply<Joining> {
    let keys = [visitor.key()];
    app.limits.take(&keys, now()).map_err(too_many)?;
    let Some(joining) = app.store.invitation(codes::hash(code), now()).await? else {
        tracing::warn!(address = %visitor, "wrong link");
        return Err(Failure::forbidden(WRONG_LINK));
    };
    app.limits.give_back(&keys);
    Ok(joining)
}

pub(super) async fn join(
    State(app): State<Shared>,
    visitor: Visitor,
    headers: HeaderMap,
    form: Form<Join>,
) -> Reply<Response> {
    let form = body(form)?;
    let joining = find(&app, &visitor, &form.code).await?;
    if joining == Joining::Account {
        check_name(&form.name).map_err(Failure::invalid)?;
    }
    check_password(&form.password).map_err(Failure::invalid)?;
    let hash = app
        .passwords
        .hash(form.password)
        .await
        .map_err(super::busy)??;
    let entered = app
        .store
        .join(codes::hash(&form.code), form.name, hash, now())
        .await?;
    let account = match entered {
        Entered::Done(account) => account,
        Entered::Wrong => return Err(Failure::forbidden(WRONG_LINK)),
        Entered::Taken => {
            return Err(Failure::new(
                StatusCode::CONFLICT,
                rustycrew_proto::ErrorCode::Conflict,
                "This name is taken. Choose another.",
            ));
        }
    };
    if joining != Joining::Account {
        entry::end_clients(&app, &account.id, None);
    }
    tracing::info!(account = account.name, address = %visitor, "a link was used");
    entry::open(&app, account, &form.browser, &headers).await
}
