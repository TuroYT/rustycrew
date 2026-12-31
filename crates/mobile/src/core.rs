//! What the shell calls.

use crate::{
    address::PairingLink,
    answer::Answered,
    connect::{ConnectAccount, ConnectMachines, SignedIn},
    error::CoreError,
    machines::{Machine, Machines},
    pairing,
    remote::Net,
    routes::{Route, Ways},
    session::Session,
    shell::{Keystore, Page, Vault, delete_key},
    socket,
    watch::{Watch, Watcher},
};
use rustls::ClientConfig;
use rustycrew_i18n::t;
use std::{future::Future, sync::Arc, time::Duration};
use tokio::{runtime::Runtime, time::timeout};

/// How long a list of machines waits for a direct way when Connect has answered.
const DIRECT_PATIENCE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Forgotten {
    /// The machine removed this phone from its devices too.
    Everywhere,
    /// The machine could not be reached. It still lists this phone, whose key is gone.
    OnlyHere,
}

/// One per app. It keeps the network threads until it is dropped.
#[derive(uniffi::Object)]
pub struct Core {
    /// Always there until the drop.
    runtime: Option<Runtime>,
    device_name: String,
    net: Net,
}

#[uniffi::export]
impl Core {
    /// Reads the saved machines, so it may block. `device_name` is what the machines show in
    /// their list, such as `RustyCrew on Pixel 9`.
    #[uniffi::constructor]
    pub fn new(
        device_name: String,
        keys: Arc<dyn Keystore>,
        vault: Arc<dyn Vault>,
    ) -> Result<Arc<Self>, CoreError> {
        Self::with_tls(device_name, keys, vault, socket::system_tls()?).map(Arc::new)
    }

    pub async fn machines(&self) -> Vec<Machine> {
        self.net.machines.all().await
    }

    /// Pairs with the machine of a link or of an address and a code typed by hand. Fails with
    /// [`CoreError::AlreadyPaired`] when this phone has an approval there: ask, then call again
    /// with `replace`. The code is not used up by that. Fails with [`CoreError::NeedsConnect`]
    /// when the machine is behind a Connect server where this phone is not signed in.
    pub async fn pair(&self, link: PairingLink, replace: bool) -> Result<Machine, CoreError> {
        let net = self.net.clone();
        let name = self.device_name.clone();
        self.run(async move {
            pairing::pair(&net, &link, &name, replace)
                .await
                .map(|record| Machine::from(&record))
        })
        .await
    }

    /// Connects a page to a machine and keeps it connected until the session ends.
    pub async fn open(&self, machine: String, page: Arc<dyn Page>) -> Result<Session, CoreError> {
        let net = self.net.clone();
        self.run(async move {
            let record = net.machines.find(&machine).await?;
            Ok(Session::start(net, record, page))
        })
        .await
    }

    /// Watches every machine for what needs the user, until the watch ends.
    pub async fn watch(&self, watcher: Arc<dyn Watcher>) -> Result<Watch, CoreError> {
        let net = self.net.clone();
        self.run(async move { Ok(Watch::start(net, watcher)) })
            .await
    }

    /// Allows or declines one request of an agent, the one of a [`crate::PhoneNotice`]. Returns
    /// within 20 s. Fails only when the machine is not in the list any more.
    pub async fn answer(
        &self,
        machine: String,
        thread: String,
        request: String,
        allow: bool,
    ) -> Result<Answered, CoreError> {
        let net = self.net.clone();
        self.run(async move {
            let record = net.machines.find(&machine).await?;
            Ok(net.answer(&record, thread, request, allow).await)
        })
        .await
    }

    /// Where a machine answers now. It proves its key; the phone signs nothing.
    pub async fn route(&self, machine: String) -> Result<Route, CoreError> {
        let net = self.net.clone();
        self.run(async move {
            let record = net.machines.find(&machine).await?;
            let mut reached = net.race(&record, Ways::All).await?;
            if reached.place.direct().is_none() {
                // A session goes over to a direct way that is slower to answer, so that is the one.
                let direct = net.race(&record, Ways::Direct);
                if let Ok(Ok(direct)) = timeout(DIRECT_PATIENCE, direct).await {
                    reached = direct;
                }
            }
            reached.wire.close_circuit(reached.circuit);
            reached.wire.finish().await;
            Ok(reached.place.route())
        })
        .await
    }

    /// Removes a machine and this phone's key for it, after asking the machine to remove the
    /// phone. End its session first.
    pub async fn forget(&self, machine: String) -> Result<Forgotten, CoreError> {
        let net = self.net.clone();
        self.run(async move {
            let record = net.machines.find(&machine).await?;
            let forgotten = match net.connect(&record, Ways::All).await {
                Ok(mut opened) => match opened.log_out().await {
                    Ok(()) => Forgotten::Everywhere,
                    Err(_) => Forgotten::OnlyHere,
                },
                // The machine says itself that it does not know the phone.
                Err(CoreError::NotApproved(_)) => Forgotten::Everywhere,
                Err(_) => Forgotten::OnlyHere,
            };
            net.machines.remove(&record.alias).await?;
            delete_key(net.keys, record.alias).await?;
            Ok(forgotten)
        })
        .await
    }

    /// The Connect server of this phone, also after signing out of it.
    pub async fn connect_account(&self) -> Option<ConnectAccount> {
        let account = self.net.machines.account().await;
        account.as_ref().map(ConnectAccount::from)
    }

    /// Signs in to a Connect server. With `replace`, in place of the one before. Otherwise nothing
    /// is sent when there is another one, and it fails with [`CoreError::OtherConnect`].
    pub async fn sign_in(
        &self,
        address: String,
        name: String,
        password: String,
        replace: bool,
    ) -> Result<SignedIn, CoreError> {
        let (net, device) = (self.net.clone(), self.device_name.clone());
        self.run(async move {
            net.sign_in(&address, &name, password, &device, replace)
                .await
        })
        .await
    }

    /// Returns whether the server was told. When it was not, it still lists this phone among
    /// the sessions. Machines keep their approvals.
    pub async fn sign_out(&self) -> Result<bool, CoreError> {
        let net = self.net.clone();
        self.run(async move { net.sign_out().await }).await
    }

    /// The machines of the account, once they differ from the list of the tag `known`, or after
    /// 25 s. An empty tag asks for the list as it is. Fails with [`CoreError::SignedOut`] when
    /// there is no session.
    pub async fn connect_machines(&self, known: String) -> Result<ConnectMachines, CoreError> {
        let net = self.net.clone();
        self.run(async move { net.machines_of_connect(&known).await })
            .await
    }
}

impl Core {
    /// Until when the user was told by the only machine.
    #[cfg(test)]
    pub(crate) async fn machines_told_until(&self) -> i64 {
        let machines = self.net.machines.records().await;
        machines[0].told_until.unwrap_or_default()
    }

    /// [`Self::answer`] with less time.
    #[cfg(test)]
    pub(crate) async fn answer_within(&self, patience: Duration, machine: &str) -> Answered {
        let record = self.net.machines.find(machine).await.unwrap();
        self.net
            .answer_within(patience, &record, "t".into(), "a".into(), true)
            .await
    }

    /// With other certificates than those of the system.
    pub(crate) fn with_tls(
        device_name: String,
        keys: Arc<dyn Keystore>,
        vault: Arc<dyn Vault>,
        tls: Arc<ClientConfig>,
    ) -> Result<Self, CoreError> {
        let start = |error: String| CoreError::Start(error);
        let mut instance = [0; 16];
        getrandom::fill(&mut instance).map_err(|error| start(error.to_string()))?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("rustycrew")
            .enable_all()
            .build()
            .map_err(|error| start(error.to_string()))?;
        Ok(Self {
            runtime: Some(runtime),
            device_name,
            net: Net {
                tls,
                keys,
                machines: Arc::new(Machines::load(vault)?),
                instance,
            },
        })
    }

    /// Runs a call on the core's own threads: the shell awaits it from any thread of its own.
    async fn run<T: Send + 'static>(
        &self,
        call: impl Future<Output = Result<T, CoreError>> + Send + 'static,
    ) -> Result<T, CoreError> {
        let Some(runtime) = &self.runtime else {
            return Err(CoreError::Start(
                t!("it has stopped", "elle s’est arrêtée").into(),
            ));
        };
        runtime
            .spawn(call)
            .await
            .unwrap_or_else(|error| Err(CoreError::Start(error.to_string())))
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // The shell may drop the core on a thread that must not wait.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}
