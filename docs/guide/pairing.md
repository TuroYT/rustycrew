---
title: Pair a phone or another computer
description: Open the same threads from another device, on your network or through Tailscale, and cut it off again.
group: Set up
order: 20
---

# Pair a phone or another computer

RustyCrew listens on `127.0.0.1`, which only the computer itself can reach. To use it from
another device, let it listen on the network, then pair the device.

A device with full access can run any command as you. Read [Security](security.md) first.

## On your local network

1. Start the server with an address that others can reach:

   ```sh
   rustycrew --host 0.0.0.0
   ```

   It prints a warning that ends with "Use it on networks you trust, or behind HTTPS."
2. Open **Settings > Sharing & access** on the computer. Choose the address, **Full access** or
   **Read only**, and press **Create link**.
3. Scan the QR code with the phone, or open the link on the other computer. The page asks for
   the code only if the link did not carry it.

In a terminal, `rustycrew pair` does the same. It prints the QR code, the link and the code.

The link works once and expires after 15 minutes. After that the device stays paired until you
revoke it.

If the phone does not reach the address, look at the firewall of the computer: it must let in
TCP port 4577.

## Through Tailscale

[Tailscale](https://tailscale.com) puts your devices on a private network, wherever they are.
With `--host 0.0.0.0`, the Tailscale address of the computer is in the list of
**Sharing & access**, after those of the local network. Traffic between the devices is encrypted
by Tailscale.

To listen on that address only, give it instead of `0.0.0.0`:

```sh
rustycrew --host 100.101.102.103
```

## Behind HTTPS

Any reverse proxy that passes WebSockets on works. Leave the server on `127.0.0.1`, and tell it
the name that people type:

```sh
rustycrew --allow-host crew.example.com
rustycrew pair --address https://crew.example.com
```

The proxy must keep the `Host` header. Without `--allow-host`, the page says "This host name is
not accepted. Start RustyCrew with --allow-host to add it."

Browsers allow notifications only on HTTPS and on `localhost`, so a phone on plain
`http://192.168.…` gets none.

We do not advise putting RustyCrew on the public internet. A paired device is the only lock
between a visitor and a shell on your computer.

## Read-only devices

A read-only device follows every thread and the changes that a thread made. It cannot write,
approve, open a terminal, browse files, or see the other devices. To change what a device may
do, revoke it and pair it again.

## Cut a device off

**Settings > Sharing & access** lists the devices with their last visit. **Revoke** ends the
session at once, **Revoke others** all but the one you are using. In a terminal:

```sh
rustycrew devices list
rustycrew devices revoke dev_…
```

The end of the id is enough. Both commands also work while the server is stopped.

## From anywhere, without Tailscale

RustyCrew Connect is meant for that: a relay you host yourself. It is in progress and not
released. You already see its settings under **Sharing & access**, and the command
`rustycrew connect`; both need such a relay and do nothing until you link one. Its
[design](https://github.com/TuroYT/rustycrew/blob/main/docs/CONNECT.md) is public, and
[Security](security.md#if-you-link-it-to-a-connect-server) says what the relay gets to see.
