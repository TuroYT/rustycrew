//! What the shell calls.

use crate::{
    address::PairingLink,
    error::CoreError,
    machines::{Machine, Machines},
    pairing,
    remote::Net,
    session::Session,
    shell::{Keystore, Page, Vault, delete_key},
    socket,
};
use rustls::ClientConfig;
use std::{future::Future, sync::Arc};
use tokio::runtime::Runtime;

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
    machines: Arc<Machines>,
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
        self.machines.all().await
    }

    /// Pairs with the machine of a link or of an address and a code typed by hand. Fails with
    /// [`CoreError::AlreadyPaired`] when this phone has an approval there: ask, then call again
    /// with `replace`. The code is not used up by that.
    pub async fn pair(&self, link: PairingLink, replace: bool) -> Result<Machine, CoreError> {
        let (net, machines) = (self.net.clone(), self.machines.clone());
        let name = self.device_name.clone();
        self.run(async move {
            pairing::pair(&net, &machines, &link, &name, replace)
                .await
                .map(|record| Machine::from(&record))
        })
        .await
    }

    /// Connects a page to a machine and keeps it connected until the session ends.
    pub async fn open(&self, machine: String, page: Arc<dyn Page>) -> Result<Session, CoreError> {
        let (net, machines) = (self.net.clone(), self.machines.clone());
        self.run(async move {
            let record = machines.find(&machine).await?;
            Ok(Session::start(net, machines, record, page))
        })
        .await
    }

    /// The address at which a machine answers now. It proves its key; the phone signs nothing.
    pub async fn route(&self, machine: String) -> Result<String, CoreError> {
        let (net, machines) = (self.net.clone(), self.machines.clone());
        self.run(async move {
            let record = machines.find(&machine).await?;
            let mut reached = net.race(&record).await?;
            reached.wire.close_circuit(reached.circuit);
            reached.wire.finish().await;
            Ok(reached.address.to_string())
        })
        .await
    }

    /// Removes a machine and this phone's key for it, after asking the machine to remove the
    /// phone. End its session first.
    pub async fn forget(&self, machine: String) -> Result<Forgotten, CoreError> {
        let (net, machines) = (self.net.clone(), self.machines.clone());
        self.run(async move {
            let record = machines.find(&machine).await?;
            let forgotten = match net.connect(&record).await {
                Ok(mut opened) => match opened.log_out().await {
                    Ok(()) => Forgotten::Everywhere,
                    Err(_) => Forgotten::OnlyHere,
                },
                // The machine says itself that it does not know the phone.
                Err(CoreError::NotApproved(_)) => Forgotten::Everywhere,
                Err(_) => Forgotten::OnlyHere,
            };
            machines.remove(&record.alias).await?;
            delete_key(net.keys, record.alias).await?;
            Ok(forgotten)
        })
        .await
    }
}

impl Core {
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
            machines: Arc::new(Machines::load(vault)?),
            net: Net {
                tls,
                keys,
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
            return Err(CoreError::Start("it has stopped".into()));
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
