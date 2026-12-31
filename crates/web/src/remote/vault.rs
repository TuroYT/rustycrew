//! What makes this browser known to machines: one key for each, made here and kept in IndexedDB.
//! The private half cannot be read, not even by this page, which only asks for signatures.

use crate::net::http::device_name;
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use leptos::prelude::window;
use rustycrew_i18n::t;
use rustycrew_peer::{Challenge, DeviceKey, DeviceSigner, MAX_ABOUT, MachineKey, Proof, Signature};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    CryptoKey, IdbDatabase, IdbObjectStore, IdbRequest, IdbTransactionMode, SubtleCrypto,
};

const DATABASE: &str = "rustycrew";
const STORE: &str = "approvals";
/// Says to the machine that a page of a Connect server connects, which its rule for browsers is
/// about.
const FROM_A_PAGE: &str = "\nbrowser";

/// Written to be shown as it is.
type Reply<T> = Result<T, String>;

/// The machine answers to `key`, and knows this browser by `device`.
#[derive(Clone)]
pub struct Approval {
    pub key: MachineKey,
    /// What the Connect server called the machine.
    id: String,
    device: DeviceKey,
    signer: CryptoKey,
}

/// A key as 64 hexadecimal digits, as Connect writes it.
pub fn hex(key: &MachineKey) -> String {
    let digits = key.as_bytes().iter();
    digits.map(|byte| format!("{byte:02x}")).collect()
}

pub fn from_hex(text: &str) -> Option<MachineKey> {
    if text.len() != 64 || !text.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; 32];
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * at..2 * at + 2], 16).ok()?;
    }
    Some(MachineKey::from_bytes(bytes))
}

fn no_store(_: JsValue) -> String {
    t!(
        "This browser does not let this page keep a key. Leave the private window, or allow site data for this address, then try again.",
        "Ce navigateur ne permet pas à cette page de conserver une clé. Quittez la navigation privée ou autorisez les données de site pour cette adresse, puis réessayez."
    )
    .to_owned()
}

fn no_key(_: JsValue) -> String {
    t!(
        "This browser cannot make a key for this page. Open it over HTTPS, in a current browser.",
        "Ce navigateur ne peut pas créer de clé pour cette page. Ouvrez-la en HTTPS, dans un navigateur à jour."
    )
    .to_owned()
}

fn subtle() -> Reply<SubtleCrypto> {
    if !window().is_secure_context() {
        return Err(no_key(JsValue::UNDEFINED));
    }
    Ok(window().crypto().map_err(no_key)?.subtle())
}

fn object(entries: &[(&str, &JsValue)]) -> Object {
    let object = Object::new();
    for (name, value) in entries {
        // Fails only on objects that are frozen.
        let _ = Reflect::set(&object, &(*name).into(), value);
    }
    object
}

impl Approval {
    /// A new key for the machine `id`, which has the key `key`. Nothing is kept yet.
    pub async fn new(key: MachineKey, id: &str) -> Reply<Self> {
        let subtle = subtle()?;
        let curve = object(&[("name", &"ECDSA".into()), ("namedCurve", &"P-256".into())]);
        let uses = Array::of2(&"sign".into(), &"verify".into());
        let pair = subtle.generate_key_with_object(&curve, false, &uses);
        let pair = JsFuture::from(pair.map_err(no_key)?)
            .await
            .map_err(no_key)?;
        let half = |name: &str| -> Reply<CryptoKey> {
            let half = Reflect::get(&pair, &name.into()).map_err(no_key)?;
            half.dyn_into().map_err(no_key)
        };
        let public = subtle.export_key("raw", &half("publicKey")?);
        let public = JsFuture::from(public.map_err(no_key)?)
            .await
            .map_err(no_key)?;
        let device = DeviceKey::from_bytes(&Uint8Array::new(&public).to_vec());
        Ok(Self {
            key,
            id: id.to_owned(),
            device: device.map_err(|error| error.to_string())?,
            signer: half("privateKey")?,
        })
    }

    /// Shows a machine that this browser holds the key, and says what this browser is.
    pub async fn prove(&self, challenge: &Challenge) -> Reply<Proof> {
        Proof::make(self, challenge, about(&device_name())).await
    }

    fn write(&self) -> JsValue {
        object(&[
            ("id", &self.id.as_str().into()),
            ("device", &Uint8Array::from(&self.device.as_bytes()[..])),
            ("signer", &self.signer),
        ])
        .into()
    }

    fn read(key: MachineKey, record: &JsValue) -> Option<Self> {
        let get = |name: &str| Reflect::get(record, &name.into()).ok();
        Some(Self {
            key,
            id: get("id")?.as_string()?,
            device: DeviceKey::from_bytes(&Uint8Array::new(&get("device")?).to_vec()).ok()?,
            signer: get("signer")?.dyn_into().ok()?,
        })
    }
}

fn about(name: &str) -> Vec<u8> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let room = name.floor_char_boundary(MAX_ABOUT - FROM_A_PAGE.len());
    format!("{}{FROM_A_PAGE}", &name[..room]).into_bytes()
}

impl DeviceSigner for Approval {
    type Error = String;

    fn key(&self) -> DeviceKey {
        self.device
    }

    async fn sign(&self, challenge: &Challenge) -> Reply<Signature> {
        let how = object(&[("name", &"ECDSA".into()), ("hash", &"SHA-256".into())]);
        let message = Uint8Array::from(challenge.message());
        let signed = subtle()?.sign_with_object_and_js_u8_array(&how, &self.signer, &message);
        let signed = JsFuture::from(signed.map_err(no_key)?)
            .await
            .map_err(no_key)?;
        let signature = Signature::from_raw(&Uint8Array::new(&signed).to_vec());
        signature.map_err(|error| error.to_string())
    }
}

/// Waits for one of two handlers, which `listen` sets.
async fn settled(listen: impl Fn(&Function, &Function)) -> Result<(), JsValue> {
    let promise = Promise::new(&mut |done, failed| listen(&done, &failed));
    JsFuture::from(promise).await.map(|_| ())
}

async fn answer(request: &IdbRequest) -> Result<JsValue, JsValue> {
    settled(|done, failed| {
        request.set_onsuccess(Some(done));
        request.set_onerror(Some(failed));
    })
    .await?;
    request.result()
}

async fn open() -> Result<IdbDatabase, JsValue> {
    let factory = window().indexed_db()?.ok_or(JsValue::UNDEFINED)?;
    let request = factory.open_with_u32(DATABASE, 1)?;
    let opening = request.clone();
    // Lives until the database is open.
    let create = Closure::<dyn Fn()>::new(move || {
        let database = opening.result().ok();
        if let Some(database) = database.and_then(|db| db.dyn_into::<IdbDatabase>().ok()) {
            // Fails when it exists, which is as good.
            let _ = database.create_object_store(STORE);
        }
    });
    request.set_onupgradeneeded(Some(create.as_ref().unchecked_ref()));
    answer(&request).await?.dyn_into()
}

/// Does one thing with the approvals and waits until it is on the disk.
async fn with<T>(
    mode: IdbTransactionMode,
    act: impl AsyncFnOnce(&IdbObjectStore) -> Result<T, JsValue>,
) -> Result<T, JsValue> {
    let database = open().await?;
    let transaction = database.transaction_with_str_and_mode(STORE, mode)?;
    let (done, over) = futures_channel::oneshot::channel::<bool>();
    // Heard before the first request, since it may end with the last of them.
    let done = std::cell::Cell::new(Some(done));
    let done = std::rc::Rc::new(done);
    let ends = |kept: bool| {
        let done = done.clone();
        Closure::<dyn Fn()>::new(move || {
            if let Some(done) = done.take() {
                let _ = done.send(kept);
            }
        })
    };
    let (kept, lost) = (ends(true), ends(false));
    transaction.set_oncomplete(Some(kept.as_ref().unchecked_ref()));
    transaction.set_onabort(Some(lost.as_ref().unchecked_ref()));
    let result = act(&transaction.object_store(STORE)?).await?;
    let kept = over.await.unwrap_or(false);
    database.close();
    if kept {
        Ok(result)
    } else {
        Err(JsValue::UNDEFINED)
    }
}

pub async fn load(key: &MachineKey) -> Reply<Option<Approval>> {
    let name = hex(key).into();
    let record = with(IdbTransactionMode::Readonly, async |store| {
        answer(&store.get(&name)?).await
    });
    let record = record.await.map_err(no_store)?;
    Ok(Approval::read(*key, &record))
}

/// Whether this browser was approved by a machine that had this place in the list and another
/// key.
pub async fn knew_another(id: &str, key: &MachineKey) -> bool {
    let all = with(IdbTransactionMode::Readonly, async |store| {
        let keys = answer(&store.get_all_keys()?).await?;
        let records = answer(&store.get_all()?).await?;
        Ok((Array::from(&keys), Array::from(&records)))
    });
    let Ok((keys, records)) = all.await else {
        return false;
    };
    let own = hex(key);
    keys.iter().zip(records.iter()).any(|(key, record)| {
        let named = Reflect::get(&record, &"id".into()).ok();
        key.as_string().as_deref() != Some(own.as_str())
            && named.and_then(|named| named.as_string()).as_deref() == Some(id)
    })
}

pub async fn save(approval: &Approval) -> Reply<()> {
    let (name, record) = (hex(&approval.key).into(), approval.write());
    let saved = with(IdbTransactionMode::Readwrite, async |store| {
        answer(&store.put_with_key(&record, &name)?).await
    });
    saved.await.map_err(no_store)?;
    // Browsers may clear what a page did not ask to keep. The answer changes nothing here.
    if let Ok(keeping) = window().navigator().storage().persist() {
        let _ = JsFuture::from(keeping).await;
    }
    Ok(())
}

pub async fn forget(key: &MachineKey) -> Reply<()> {
    let name = hex(key).into();
    let gone = with(IdbTransactionMode::Readwrite, async |store| {
        answer(&store.delete(&name)?).await
    });
    gone.await.map(|_| ()).map_err(no_store)
}

pub async fn forget_all() -> Reply<()> {
    let gone = with(IdbTransactionMode::Readwrite, async |store| {
        answer(&store.clear()?).await
    });
    gone.await.map(|_| ()).map_err(no_store)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_as_hexadecimal() {
        let key = MachineKey::from_bytes(std::array::from_fn(|at| (at * 7) as u8));
        assert_eq!(from_hex(&hex(&key)), Some(key));
        assert_eq!(from_hex(&hex(&key).to_uppercase()), Some(key));
        for wrong in ["", "ab", &"a".repeat(63), &"a".repeat(65), &"g".repeat(64)] {
            assert_eq!(from_hex(wrong), None, "{wrong}");
        }
        assert_eq!(from_hex(&"é".repeat(32)), None);
    }

    #[test]
    fn a_name_fits_and_cannot_hide_the_mark() {
        assert_eq!(about("Firefox on Linux"), b"Firefox on Linux\nbrowser");
        assert_eq!(about("a\nphone"), b"aphone\nbrowser");
        for name in ["é".repeat(600), "a".repeat(1016), "a".repeat(1017)] {
            let about = String::from_utf8(about(&name)).unwrap();
            assert!(about.len() <= MAX_ABOUT);
            assert!(about.ends_with(FROM_A_PAGE));
        }
    }
}
