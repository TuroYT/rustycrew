//! Approving this phone on a machine, with the code that the machine shows.

use crate::{
    address::{self, Address, PairingLink},
    error::CoreError,
    machines::{Record, hex},
    remote::{Net, Opened},
    routes::Place,
    session::machine_name,
    shell::{create_key, delete_key},
};
use rustycrew_peer::{Goal, MachineKey, PairingKey};
use rustycrew_proto::rpc::ServerAddresses;

/// `replace` says that the user agreed to replace an approval this phone already has.
pub(crate) async fn pair(
    net: &Net,
    link: &PairingLink,
    device_name: &str,
    replace: bool,
) -> Result<Record, CoreError> {
    let code = PairingKey::from_code(&link.code).map_err(|_| CoreError::BadCode)?;
    let place = match &link.machine {
        Some(machine) => net.relay_to(&link.address, machine).await?,
        None => Place::Direct(Address::parse(&link.address)?),
    };
    let machines = &net.machines;
    let reached = net.reach(&place, Goal::Pair(code)).await?;
    let known = machines.by_key(&reached.machine).await;
    // Nothing was proved yet, so the code is still good for a second try.
    if let Some(known) = &known
        && !replace
    {
        return Err(CoreError::AlreadyPaired(known.name.clone()));
    }

    // A new key each time: the old approval stays usable until this one is accepted.
    let machine = reached.machine;
    let alias = new_alias(&machine)?;
    let keys = net.keys.clone();
    let device = create_key(keys.clone(), alias.clone()).await?;
    let called = place.machine();
    let proving = net.prove(reached, device, alias.clone(), device_name, &called, true);
    let mut opened = match proving.await {
        Ok(opened) => opened,
        Err(error) => {
            // The reason of the failure matters more than a key that nobody accepted.
            let _ = delete_key(keys, alias).await;
            return Err(error);
        }
    };

    let name = machine_name(&opened.about).unwrap_or(called);
    let mut record = Record::new(machine, device, name, alias, place.direct());
    // The ways to the machine are the same, also when this pairing went through Connect.
    if let Some(known) = &known {
        record.learn(place.direct(), &known.routes());
    }
    // Saved before anything else, since the machine has spent its code.
    if let Err(error) = machines.put(record.clone()).await {
        let _ = delete_key(keys, record.alias).await;
        return Err(error);
    }
    if let Some(known) = known {
        let _ = delete_key(keys, known.alias).await;
    }
    if learn(&mut opened, &mut record, &place).await {
        machines.put(record.clone()).await?;
    }
    opened.finish().await;
    Ok(record)
}

/// Whether the machine said where else it can be reached. One that does not is still paired.
async fn learn(opened: &mut Opened, record: &mut Record, place: &Place) -> bool {
    match opened.call(ServerAddresses {}).await {
        Ok(Ok(listed)) => {
            record.learn(place.direct(), &address::reachable(&listed));
            true
        }
        _ => false,
    }
}

fn new_alias(machine: &MachineKey) -> Result<String, CoreError> {
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|error| CoreError::Start(error.to_string()))?;
    let machine = hex(&machine.as_bytes()[..4]);
    Ok(format!("machine-{machine}-{}", hex(&random)))
}
