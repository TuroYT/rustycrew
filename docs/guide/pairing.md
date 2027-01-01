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

## With the Android app

The app shows the same page, and adds what a browser on plain HTTP cannot do: notifications while it is
closed, several machines in one list, a lock with the fingerprint or the PIN, and an encrypted
connection on any network. It needs Android 12 or later and an up-to-date Android System WebView. It was
tried on Android emulators, not on a real phone.

1. On the phone, open the [latest release](https://github.com/TuroYT/rustycrew/releases/latest) and download the file that
   ends in `-android.apk`. In a new release it can arrive a few minutes after the other files. Until then, take
   it from the [release before](https://github.com/TuroYT/rustycrew/releases).
2. Open it. Android asks once whether your browser may install apps.

The app talks to your machines and your Connect server only. It asks GitHub for a new version when you
press the button for it, under **Settings > General > This phone**.

In the app, choose **Scan a code** and scan the one that **Create link** or `rustycrew pair` shows.

## With the iPhone and iPad app

It does the same as the Android app, except for notifications and updates: Apple allows both only to makers with a
paid account, which RustyCrew does not have. For the same reason there is no file to install. You build
the app yourself, with a Mac and a free Apple account, as
[its page](https://github.com/TuroYT/rustycrew/blob/main/ios/README.md) tells, and again every 7 days.
It needs iOS 18. So far it has only run in the simulator of GitHub's machines, never on a real device.

1. In the app, choose **Scan a code** and scan the one that **Create link** or `rustycrew pair` shows. Do not
   use the camera app of the iPhone for it: it opens the link in Safari, which uses up the code.
2. iOS asks whether RustyCrew may find devices on your network. Allow it and try again if the first try fails. The
   answer is under **Settings > Privacy & Security > Local Network**.

A link works too: copy it, then press **Paste a link**.

To send text or files from another app, press **Share** there and choose RustyCrew. Then open RustyCrew,
which asks for the machine and the thread.

## From anywhere, without Tailscale

RustyCrew Connect is meant for that. It is a relay in one container on a server with a domain name.
Your machine opens a connection to it, so no port has to be open at home.

From the app, in a few steps:

1. Open **Settings > Sharing & access** on the computer. The **Connect** field already holds the
   address of a server run by the maintainer of RustyCrew. Keep it or type your own. Nothing is
   sent to it before the next step.
2. Press **Show QR code** and scan it with the phone.
3. On the phone, create an account or sign in, then press **Add machine**.
4. The computer asks you to confirm. Press **Link machine**, then open the machine from the phone.

From another browser or one of the apps, sign in at the same address and choose the machine. The
first time it asks for a code of `rustycrew pair`.

### All your machines in one list

With two machines or more in your account, **All machines** at the top of the sidebar lists the threads of all
of them, those that wait for you first. The page of your account has the same list. Press the
name of a machine to see its threads alone. A thread of another machine opens on the page of that machine.

The search of the sidebar covers the other machines too, with their messages when they are online. The
command palette finds their threads by title.

Each machine still has to approve this browser once: until then the list says "Not approved here", and **Approve** leads
to the code. A machine that is off keeps its last known threads in the list, with the time it was last
seen. The browser remembers their titles for this, and forgets them when you sign out.

This list is for browsers that go through RustyCrew Connect. The address of a single machine shows that machine
only, and the Android app shows one machine at a time.

To host your own server:

1. Start the image `ghcr.io/turoyt/rustycrew-connect` behind your proxy, as
   [Deployment](https://github.com/TuroYT/rustycrew/blob/main/docs/CONNECT.md#deployment) says.
2. Open its address. The log of the container has the code for the first account.
3. Type your address in the **Connect** field, or run `rustycrew connect link
   https://connect.example.com`.

Your server takes new accounts by invitation only, unless you open registration in its settings.

A phone cannot open the address that only the computer itself can reach, `127.0.0.1`, so RustyCrew
draws no QR code for it.

[Security](security.md#if-you-link-it-to-a-connect-server) says what the relay gets to see.
