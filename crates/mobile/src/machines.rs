//! The approved machines and the file that keeps them.

use crate::{
    address::Address,
    connect::Account,
    error::CoreError,
    shell::{Vault, blocking},
};
use rustycrew_i18n::t;
use rustycrew_peer::{DeviceKey, MachineKey};
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex, watch};

/// More addresses than a computer has networks in use.
const MAX_ADDRESSES: usize = 8;
const FILE_VERSION: u32 = 1;

/// A machine that approved this phone, as the shell shows it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Machine {
    /// Its public key. Stays the same when its name or address changes.
    pub id: String,
    pub name: String,
    /// Tried together, and the first that proves its key is used. Empty for a machine that is
    /// only reached through Connect.
    pub addresses: Vec<String>,
    /// Milliseconds since 1970.
    pub added_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Record {
    #[serde(with = "as_hex")]
    pub key: MachineKey,
    /// This phone's public key for the machine.
    #[serde(with = "as_hex")]
    pub device: DeviceKey,
    pub name: String,
    /// Name of this phone's key in the shell's key store.
    pub alias: String,
    /// The one that was used for pairing or last worked comes first.
    pub addresses: Vec<String>,
    pub added_at: i64,
    /// By the clock of the machine: the user was told what ended until then. `None` as long as no
    /// notice was ever wanted.
    #[serde(default)]
    pub told_until: Option<i64>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct File {
    version: u32,
    machines: Vec<Record>,
    #[serde(default)]
    connect: Option<Account>,
}

impl Default for File {
    fn default() -> Self {
        Self {
            version: FILE_VERSION,
            machines: Vec::new(),
            connect: None,
        }
    }
}

impl Record {
    pub fn new(
        key: MachineKey,
        device: DeviceKey,
        name: String,
        alias: String,
        address: Option<&Address>,
    ) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            key,
            device,
            name,
            alias,
            addresses: address.iter().map(ToString::to_string).collect(),
            added_at: i64::try_from(now.as_millis()).unwrap_or(i64::MAX),
            told_until: None,
        }
    }

    pub fn id(&self) -> String {
        hex(self.key.as_bytes())
    }

    pub fn routes(&self) -> Vec<Address> {
        self.addresses
            .iter()
            .filter_map(|address| Address::parse(address).ok())
            .collect()
    }

    /// Puts the address that works first and keeps the others.
    pub fn prefer(&mut self, working: &Address) {
        let others = self.routes();
        self.learn(Some(working), &others);
    }

    /// Puts the address that works first, then those that the machine gives now. Addresses it
    /// no longer gives are forgotten, but the one that works never is. `None` is a machine
    /// reached through Connect: the address that worked last then stays, since the machine may not
    /// know it, such as a port that a router passes on.
    pub fn learn(&mut self, working: Option<&Address>, listed: &[Address]) {
        let first = match working {
            Some(working) => Some(working.to_string()),
            None => self.addresses.first().cloned(),
        };
        let mut addresses: Vec<_> = first.into_iter().collect();
        for address in listed.iter().map(Address::to_string) {
            if !addresses.contains(&address) {
                addresses.push(address);
            }
        }
        addresses.truncate(MAX_ADDRESSES);
        self.addresses = addresses;
    }
}

impl From<&Record> for Machine {
    fn from(record: &Record) -> Self {
        Self {
            id: record.id(),
            name: record.name.clone(),
            addresses: record.addresses.clone(),
            added_at: record.added_at,
        }
    }
}

/// The list and the Connect account, always the same as the file: a change that cannot be saved is
/// not made.
pub(crate) struct Machines {
    vault: Arc<dyn Vault>,
    file: Mutex<File>,
    changed: watch::Sender<()>,
}

impl Machines {
    /// Blocks while the shell reads its file.
    pub fn load(vault: Arc<dyn Vault>) -> Result<Self, CoreError> {
        let file = match vault.load().map_err(storage)? {
            Some(bytes) => read(&bytes)?,
            None => File::default(),
        };
        Ok(Self {
            vault,
            file: Mutex::new(file),
            changed: watch::Sender::new(()),
        })
    }

    pub async fn all(&self) -> Vec<Machine> {
        let file = self.file.lock().await;
        file.machines.iter().map(Machine::from).collect()
    }

    pub async fn records(&self) -> Vec<Record> {
        self.file.lock().await.machines.clone()
    }

    /// Hears of each change of the list, the account included.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub async fn find(&self, id: &str) -> Result<Record, CoreError> {
        let file = self.file.lock().await;
        let found = file.machines.iter().find(|record| record.id() == id);
        found.cloned().ok_or(CoreError::UnknownMachine)
    }

    pub async fn by_key(&self, key: &MachineKey) -> Option<Record> {
        let file = self.file.lock().await;
        let mut machines = file.machines.iter();
        machines.find(|record| record.key == *key).cloned()
    }

    /// Adds a machine, or replaces the one with the same key in its place.
    pub async fn put(&self, record: Record) -> Result<(), CoreError> {
        self.change(|file| {
            let mut known = file.machines.iter_mut();
            match known.find(|known| known.key == record.key) {
                Some(known) => *known = record,
                None => file.machines.push(record),
            }
        })
        .await
    }

    /// Changes the machine that still uses this phone key. Without effect when it was forgotten
    /// or paired again meanwhile.
    pub async fn update(
        &self,
        alias: &str,
        change: impl FnOnce(&mut Record),
    ) -> Result<(), CoreError> {
        self.change(|file| {
            let mut known = file.machines.iter_mut();
            if let Some(record) = known.find(|record| record.alias == alias) {
                change(record);
            }
        })
        .await
    }

    pub async fn remove(&self, alias: &str) -> Result<(), CoreError> {
        self.change(|file| file.machines.retain(|record| record.alias != alias))
            .await
    }

    pub async fn account(&self) -> Option<Account> {
        self.file.lock().await.connect.clone()
    }

    pub async fn set_account(&self, account: Account) -> Result<(), CoreError> {
        self.change(|file| file.connect = Some(account)).await
    }

    pub async fn update_account(&self, change: impl FnOnce(&mut Account)) -> Result<(), CoreError> {
        self.change(|file| {
            if let Some(account) = &mut file.connect {
                change(account);
            }
        })
        .await
    }

    async fn change(&self, change: impl FnOnce(&mut File)) -> Result<(), CoreError> {
        let mut file = self.file.lock().await;
        let mut changed = file.clone();
        change(&mut changed);
        if changed == *file {
            return Ok(());
        }
        let bytes = write(&changed)?;
        let vault = self.vault.clone();
        blocking(move || vault.save(bytes).map_err(storage)).await?;
        *file = changed;
        self.changed.send_replace(());
        Ok(())
    }
}

fn read(bytes: &[u8]) -> Result<File, CoreError> {
    let file: File = serde_json::from_slice(bytes).map_err(storage)?;
    if file.version > FILE_VERSION {
        return Err(storage(t!(
            "a newer version of the app wrote it",
            "une version plus récente de l’appli l’a écrite"
        )));
    }
    Ok(file)
}

fn write(file: &File) -> Result<Vec<u8>, CoreError> {
    serde_json::to_vec(file).map_err(storage)
}

fn storage(error: impl std::fmt::Display) -> CoreError {
    CoreError::Storage(error.to_string())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// Public keys in the file.
trait PublicKey: Sized {
    fn bytes(&self) -> &[u8];
    fn read(bytes: &[u8]) -> Option<Self>;
}

impl PublicKey for MachineKey {
    fn bytes(&self) -> &[u8] {
        self.as_bytes()
    }
    fn read(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self::from_bytes)
    }
}

impl PublicKey for DeviceKey {
    fn bytes(&self) -> &[u8] {
        self.as_bytes()
    }
    fn read(bytes: &[u8]) -> Option<Self> {
        Self::from_bytes(bytes).ok()
    }
}

mod as_hex {
    use super::{PublicKey, hex};
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<K: PublicKey, S: Serializer>(key: &K, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&hex(key.bytes()))
    }

    pub fn deserialize<'de, K: PublicKey, D: Deserializer<'de>>(from: D) -> Result<K, D::Error> {
        let text = String::deserialize(from)?;
        parse(&text)
            .and_then(|bytes| K::read(&bytes))
            // not translated: an error of the file, for developers
            .ok_or_else(|| D::Error::custom("not a public key"))
    }

    fn parse(text: &str) -> Option<Vec<u8>> {
        text.as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str) -> Address {
        Address::parse(text).unwrap()
    }

    fn record() -> Record {
        let key = MachineKey::from_bytes([0xab; 32]);
        let device = crate::tests::phone::device_key(7);
        Record::new(
            key,
            device,
            "désk".into(),
            "alias".into(),
            Some(&address("desk")),
        )
    }

    #[test]
    fn the_file_keeps_every_machine() {
        let full = File {
            machines: vec![record()],
            ..File::default()
        };
        for file in [full, File::default()] {
            let bytes = write(&file).unwrap();
            assert!(read(&bytes).unwrap() == file);
            // As the version before Connect wrote it.
            let old = String::from_utf8(bytes).unwrap();
            let old = old.replace(",\"connect\":null", "");
            assert!(!old.contains("connect") && read(old.as_bytes()).unwrap() == file);
        }
    }

    #[test]
    fn a_damaged_or_newer_file_is_an_error_and_not_an_empty_list() {
        let good = String::from_utf8(
            write(&File {
                machines: vec![record()],
                ..File::default()
            })
            .unwrap(),
        )
        .unwrap();
        let short = good.replace(&"ab".repeat(32), &"ab".repeat(31));
        let foreign = good.replace(&"ab".repeat(32), &format!("{}éé", "ab".repeat(30)));
        let newer = good.replace("\"version\":1", "\"version\":2");
        for damaged in ["", "{", &good[..good.len() - 1], &short, &foreign, &newer] {
            assert!(matches!(
                read(damaged.as_bytes()),
                Err(CoreError::Storage(_))
            ));
        }
    }

    #[test]
    fn the_address_that_works_stays_first_and_the_list_short() {
        let mut record = record();
        record.learn(
            Some(&address("10.0.0.1")),
            &[address("10.0.0.2"), address("10.0.0.1")],
        );
        assert_eq!(
            record.addresses,
            ["http://10.0.0.1:4577", "http://10.0.0.2:4577"]
        );
        record.learn(Some(&address("10.0.0.3")), &[]);
        assert_eq!(record.addresses, ["http://10.0.0.3:4577"]);
        let many: Vec<_> = (1..=20).map(|n| address(&format!("10.0.1.{n}"))).collect();
        record.learn(Some(&address("10.0.0.3")), &many);
        assert_eq!(record.addresses.len(), MAX_ADDRESSES);
        assert_eq!(record.addresses[0], "http://10.0.0.3:4577");
        // Through Connect, the one that worked last is kept too.
        record.learn(None, &[address("10.0.0.2")]);
        assert_eq!(
            record.addresses,
            ["http://10.0.0.3:4577", "http://10.0.0.2:4577"]
        );
        record.addresses.clear();
        record.learn(None, &[]);
        assert!(record.addresses.is_empty());
    }
}
