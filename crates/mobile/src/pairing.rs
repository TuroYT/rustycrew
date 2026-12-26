//! Approving this phone on a machine, with the code that the machine shows.

use crate::{
    address::{self, Address, PairingLink},
    error::CoreError,
    machines::{Machines, Record, hex},
    remote::{Net, Opened},
    session::machine_name,
    shell::{create_key, delete_key},
};
use rustycrew_peer::{Goal, MachineKey, PairingKey};
use rustycrew_proto::rpc::ServerAddresses;

/// `replace` says that the user agreed to replace an approval this phone already has.
pub(crate) async fn pair(
    net: &Net,
    machines: &Machines,
    link: &PairingLink,
    device_name: &str,
    replace: bool,
) -> Result<Record, CoreError> {
    let address = Address::parse(&link.address)?;
    let code = PairingKey::from_code(&link.code).map_err(|_| CoreError::BadCode)?;
    let reached = net.reach(&address, Goal::Pair(code)).await?;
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
    let place = address.to_string();
    let proving = net.prove(reached, device, alias.clone(), device_name, &place, true);
    let mut opened = match proving.await {
        Ok(opened) => opened,
        Err(error) => {
            // The reason of the failure matters more than a key that nobody accepted.
            let _ = delete_key(keys, alias).await;
            return Err(error);
        }
    };

    let name = machine_name(&opened.about).unwrap_or_else(|| address.host.to_string());
    let mut record = Record::new(machine, device, name, alias, &address);
    // Saved before anything else, since the machine has spent its code.
    if let Err(error) = machines.put(record.clone()).await {
        let _ = delete_key(keys, record.alias).await;
        return Err(error);
    }
    if let Some(known) = known {
        let _ = delete_key(keys, known.alias).await;
    }
    if learn(&mut opened, &mut record, &address).await {
        machines.put(record.clone()).await?;
    }
    opened.finish().await;
    Ok(record)
}

/// Whether the machine said where else it can be reached. One that does not is still paired.
async fn learn(opened: &mut Opened, record: &mut Record, address: &Address) -> bool {
    match opened.call(ServerAddresses {}).await {
        Ok(Ok(listed)) => {
            record.learn(address, &address::reachable(&listed));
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
