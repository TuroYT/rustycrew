//! The client of the site has no machine: its calls go to the made-up server, and nothing else
//! leaves the page.

use super::link::{Channel, Content, Link, Refusal, Task};
use futures_util::FutureExt;
use rustycrew_i18n::t;
use rustycrew_proto::*;
use std::future::ready;
use web_sys::Blob;

pub struct Nowhere;

fn refused() -> RpcError {
    RpcError::new(
        ErrorCode::NotFound,
        t!(
            "This is a demo without a server, so nothing can be sent.",
            "Ceci est une démo sans serveur : rien ne peut être envoyé."
        ),
    )
}

impl Link for Nowhere {
    fn connect(&self) -> Task<Result<Channel, Refusal>> {
        ready(Err(Refusal::Unreachable)).boxed_local()
    }

    fn pair(&self, _: &str) -> Task<Result<(), RpcError>> {
        ready(Err(refused())).boxed_local()
    }

    fn log_out(&self) -> Task<Result<(), RpcError>> {
        ready(Err(refused())).boxed_local()
    }

    fn upload(&self, _: &str, _: &Blob, _: Box<dyn Fn(u64)>) -> Task<Result<Attachment, RpcError>> {
        ready(Err(refused())).boxed_local()
    }

    fn fetch(&self, _: &Content) -> Task<Result<Blob, RpcError>> {
        ready(Err(refused())).boxed_local()
    }
}
