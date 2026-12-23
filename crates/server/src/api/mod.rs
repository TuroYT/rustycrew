//! One function per [`Call`], grouped by subject.

use crate::{Shared, hub::ClientId};
use rustycrew_proto::{rpc::*, *};

/// Runs a call and encodes its reply. Read-only devices were already checked.
///
/// `SettingsSave` must store `sent.keep_hidden(&stored)` and reply with
/// `Settings::for_client(device.access)`: replies are not filtered later.
#[allow(unused_variables, clippy::todo)]
pub async fn dispatch(
    app: &Shared,
    client: ClientId,
    device: &Device,
    call: Call,
) -> Result<serde_json::Value, RpcError> {
    todo!()
}
