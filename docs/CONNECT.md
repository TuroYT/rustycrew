# RustyCrew Connect

Status: steps C1 to C6 are written. A machine is linked with a code, stays online through Connect,
and opens in a browser from its list. The app reaches machines through Connect with step A2 of
[ANDROID.md](ANDROID.md).

Connect is an optional server that you host yourself. It lets a phone or another
computer reach your machines from anywhere. It is one container, one domain name and one
certificate. Machines dial out to it and open no port. Clients reach a machine through an
encrypted channel whose keys Connect does not hold.

Connect is off by default. LAN, Tailscale and pairing codes work without it. A Connect server takes
new people by invitation, unless its owner opens registration (see [Open registration](#open-registration)).
The Android app is described in [ANDROID.md](ANDROID.md). It uses the same channel.

## What the user does and sees

### Install, once

1. Start the container behind the proxy. While there is no owner, each start prints a new
   setup code in the log, valid until the owner exists or the container restarts.
2. Open `https://connect.example.com`. Type the setup code, a name and a password.
3. The machine list is empty and shows the command to run.

### Invite a member, reset one, disable one, delete one

All four are in Settings > Members, for the owner.

- **Invite a member** makes a link, `https://connect.example.com/join#7K2M-9QXD-0HTR`, valid for 24 hours and
  once. The code is after `#`, so no log or referrer has it. The owner sends it by any means. The
  person chooses a name and a password and is signed in. Up to 20 links may wait at a time.
- **Reset password** makes a link for one member, valid for one hour and once. A new one replaces the
  last. Using it sets the password, ends every session and forgets every browser of that member.
  Nothing changes before it is used, and the owner never sees the password.
- **Disable** closes at once every session, circuit and socket of the member, machines included,
  refuses sign-in and cancels the member's reset link. Machines, approvals and their data stay, so
  **Enable** brings the account back: the member signs in again, and the machines reconnect by
  themselves. The owner cannot be disabled and has no link: `reset-owner` is for that.
- **Delete** asks first, then removes the account for good, disabled or not: sessions, known browsers,
  machines, links and activity go, and every socket closes at once. The name is free again. What is on
  the machines of the member stays there, and each can be linked to another account. The owner cannot
  be deleted.

A wrong code on `/join` counts against the address like a wrong setup code.

### Add a machine

1. Run `rustycrew connect link https://connect.example.com`, or use Settings >
   Sharing & access, where the field holds the maintainer's server and nothing is sent before
   **Show QR code** is pressed. Both give a link, its QR code and a code of 8 characters. The
   request ends after 15 minutes. If no server runs, the command offers to install the background service.
2. Open the link and sign in. The page names the machine, its system and its address, and
   says "Continue only if you have just asked for this code yourself. The machine then also lets this
   browser in." Press **Add machine**.
3. The terminal always asks, and stores nothing before `y`:
   "Link this machine to account *name*, asked by Firefox on Linux (*address*)? [y/N]"
4. The page on the phone says that the machine was added and offers to open it. The machine is
   online. Without the background service, a restart of the computer leaves the
   machine offline, so the command says how to install it. It cannot do it by itself: a server
   already runs on the data folder.

The link also holds 12 characters after the code. The page keeps them from Connect and pairs this
browser with them once the machine is linked, and the question in the terminal says that the browser
gets full access. Someone who types only the 8 characters gets the machine in the list and no access.
Neither does a browser that the machine's rule stops, see below.

A second machine with the same name is shown as "desk (2), added today". A machine that has
just been added never opens by itself.

### Open registration

Off by default. The owner switches it on in Settings > Registration, once Settings > Legal notice
names a publisher and a contact. The pages `/mentions-legales`, `/confidentialite` and
`/conditions` then show them, in French or English. Until both are filled there are no legal pages, and
neither can be emptied while registration is open.

A stranger picks a name and a password at `/`, or on the page that a new machine leads to, and is a
member like any other. A member deletes their account in Settings, with their password. All of it
goes: sessions, known browsers, machines, links and activity, and every socket closes. The owner
cannot delete theirs.

| Limit | Value |
|---|---|
| Tries to create an account, from one home | 3 at once, then one every 20 minutes |
| The same from one IPv6 /48 | 10 at once, then one every 6 minutes |
| The same from everyone | 30 at once, then one every 2 minutes |
| Accounts on the server | 100, which the owner changes |
| Passwords of strangers hashed at once | 1, with 3 waiting, so that sign-in always has a place |
| Sessions and known browsers of an account | 20 each |
| Machines of an account | 20, which the owner changes |
| Sockets of one machine | 4 |
| Sockets to add a machine, from one home | 20 at once, then one every 3 s |
| The same from one IPv6 /48 | 80 at once, then one a second |
| WebSocket pings on one socket | 60 at once, then one a second; more closes it |
| Time to send the headers of a first request, or a body | 30 s |
| Time between two requests on one connection, headers included | 150 s |
| Sockets opened by the machines of an account | 60 at once, then one a second |
| Sockets of the browsers of an account | 160: a page has one for each machine that is online |
| Pages of an account waiting for the machine list | 32 |
| Link requests that one account holds | 8 |
| Bytes that a member sends through the relay | 4 MiB/s after 64 MiB, all sockets together |

A try that fails counts too, so finding out whether a name is taken costs as much as taking one.
Members see nothing of each other.

The limits for each address rest on the address that Connect reads from `X-Forwarded-For`. With two
proxies, the one next to Connect must trust the header of the one in front, for instance
`forwardedHeaders.trustedIPs` on the entrypoint of Traefik behind Caddy. Otherwise every visitor
has the address of the front proxy and shares one allowance. Settings > Overview shows the address
that the server takes you for: it must be your own.

The overview of the owner holds counts only: accounts, machines online, accounts active today and
over 30 days, and one bar for each of those days.

### Use it from another device

1. Open the address, sign in and see the machines: name, version, online or "last seen 2 h ago".
2. On a device that this machine does not know yet, the machine opens the existing pairing
   screen: "This browser is not approved on desk", with a field for the code of `rustycrew pair` or of
   Settings > Sharing & access. The code carries the access: full, or watch only.
   `rustycrew pair --address https://connect.example.com` prints a link that holds it,
   `/m/{machine}/#pair=CODE`. It is the default when the machine listens on its own only.
3. The whole app opens at `/m/{machine}/…`. The name of the machine, above the sidebar, is a menu of
   the others. Choosing one loads the page again, so nothing of one machine is left for the next.
4. With more than one machine, the sidebar has a second list, **All machines**: see below.

### All machines in one list

The page of a machine and the page of the account list the threads of every machine that approved this
browser. `crates/web/src/fleet/` does it:

- Each other machine that is online gets a socket and an encrypted session of its own, opened with the key
  that this browser was approved with. The machine applies its own rules to it: watch only, the rule
  for browsers, a revoked device. Nothing new is asked of the Connect server.
- That session only feeds the list: the `Hello`, the changes of the shell, and `threads.search`. Opening a
  thread of another machine loads the page of that machine. Rows go by machine and id together, so a
  hostile machine cannot take the place of a thread of another.
- A page that is hidden for a minute closes these sessions, and opens them again when it is looked at.
- The browser remembers the 60 latest threads of each machine, for when it is away: titles, projects,
  branches, pull request numbers and dates, never messages. They go when the machine refuses this browser, when it leaves
  the list, and when the sign-in page shows.

| State of a machine | What the list says |
|---|---|
| Off, or without network | "Offline since 14:02", its last known threads without what they do |
| Never approved this browser, or revoked it | "Not approved here", with a link to approve it. No thread |
| Takes no browsers | "Closed to browsers", no thread |
| Another version | "Page too old" or "RustyCrew too old" |
| Online and silent | "Does not answer", with the reason as a tooltip |

A page that the machine itself serves knows no other machine, and the Android app shows one at a time.

The approval stays until it is revoked or unused for 30 days, as for any device today. The
browser may also lose its key when site data is erased, so the client asks for persistent
storage, and Sharing & access says when only one full-access device is approved. That warning
matters to someone who is about to travel.

### Everyday states

| State | Screen |
|---|---|
| Machine asleep or off | "desk is offline", "Last seen 14:02". In an open conversation, a banner. It goes on by itself when the machine returns |
| Connect restarting | The existing countdown banner. Threads keep running on the machine |
| Device revoked | "This browser is no longer approved on desk", then the pairing screen |
| Browsers are blocked by the machine | "desk is closed to browsers through Connect" |
| Signed out of Connect | The sign-in page, then the same address |
| Machine removed, or of another account | "That machine is not in your list" |
| Versions too far apart | "Update RustyCrew on desk" or "Update your Connect server", with the command |

Other commands: `rustycrew connect status` and `rustycrew connect unlink`. Both work
while Connect is down and while the machine's own server is stopped. When Connect could not be told,
`unlink` says to remove the machine from its list there.

## Parts

```
browser (web client) --wss--> rustycrew-connect <--wss-- rustycrew server (dials out)
        `------------- Noise session, end to end, opaque to Connect ----'
Android app ---- the same session, straight to /peer on LAN or Tailscale, or through Connect
```

| Crate | Role |
|---|---|
| `crates/peer` (new) | Frames, streams, credit, Noise, device proof. No sockets, no clock. Builds for the host, wasm32 and Android |
| `crates/connect` (new) | The `rustycrew-connect` binary: accounts, machine list, relay, embedded web client |
| `crates/connect/api` (new) | What Connect and its pages say to each other, and the rules for names and passwords |
| `crates/assets` (new) | The web client with its headers and its build script, so that both binaries embed it |
| `crates/server` | Outbound link, `/peer` route, device keys |
| `crates/store` | Device public keys, pairing secrets, the Connect settings of the machine |
| `crates/web` | A `Link` trait under `net/`, and the Connect screens |
| `crates/cli` | `connect` subcommands, which talk to the running server with its local token |

`connect` depends on `peer`, `assets`, `proto` and `platform` only: never on `server`, `store`,
`agents`, `git` or `term`.

## Protocol

### Outer layer, which Connect reads

- Machine: `/link/machine`, bearer token. Client: `/link/client`, account session.
  Direct: `/peer` on the machine itself, same frames.
- One socket carries several numbered **circuits**. A client has one circuit per open machine,
  a machine one per connected client. Connect maps one number to the other and copies bytes.
- Binary frames: `type u8 | circuit u32 | payload`, 16 KiB of payload at most plus the
  encryption overhead.
- Types: `HELLO`, `WELCOME`, `OPEN`, `DATA`, `CREDIT`, `CLOSE(code)`, `PING`, `PONG`.
- The end that dials says `HELLO`, the other answers `WELCOME`. The client's `OPEN` says its
  versions, the purpose and the machine it wants. The machine answers with an `OPEN` that says its
  own versions. This costs one round trip, because both offers must be known before the first
  Noise message.
- A `PING` may announce how often its sender wants to be pinged. An interval outside 5 s to
  15 min is brought back into that range when it is read.
- Credit is granted by the far end: 256 KiB per circuit and direction. Connect closes a circuit
  that exceeds it. A slow phone never blocks the reading of a machine's socket.
- Each `DATA` frame costs 64 bytes of credit on top of its payload, so that tiny frames cannot
  take more memory than the credit says. `OPEN` is limited to 512 bytes, one per direction, and
  nothing may follow `CLOSE`. `CREDIT` frames that wait for the same reader must be added up into
  one. With these rules the credit bounds what Connect holds for a circuit.
- Connect decodes every frame before it forwards it, and forwards `OPEN` unchanged apart from the
  machine's name. It keeps `HELLO`, `WELCOME`, `PING` and `PONG` to itself.
- All clients share the machine's one socket. A client that breaks the protocol loses its own
  circuit and never the socket: data before the machine's answer, a second `OPEN`. When more
  than 1,024 refusals wait to be sent, further ones are not said and the client's own 10 s end
  the attempt.
- Relay buffers have a total budget (128 MiB) and a share per account (32 MiB). When one is
  reached, the circuit holding the most is closed.

### Linking, and the list

- `/link/new`: the machine makes its own token of 256 bits and sends it as its bearer. JSON text
  messages follow: it says its name, system, version and public key, and gets the code. When
  somebody asks for it, it is told by whom, and answers. After "linked", the same token opens
  `/link/machine`. Before it gives a code, Connect asks a question that only the holder of the private
  key can answer (`peer/src/check.rs`), bound to its own address: without this, anyone could take the
  place of a machine in the list by its public key. Connect keeps the hash of the token only. Texts from Connect lose their control characters
  before a terminal shows them.
- One account at a time can ask for a code. A second one is told that the code does not exist.
- 8 requests wait at most for each address, 32 for each IPv6 network (/48) and 500 in all. When all
  places are taken, a new one takes that of the network that holds the most.
- A client says its `Origin`, which must be the address of Connect. A machine must not have one.
- WebSocket close codes: 4401 the session ended or the machine was removed, 4408 silence, 4409
  another process with the same identity came, 4410 sent by a machine that unlinks itself, which
  Connect then removes from the list, 4403 the account is disabled (423 when the socket is opened):
  the machine tries again every 30 s, so it is back soon after the account is enabled. A client of such
  an account gets 4401, since its session is gone; the next sign-in tells why. 1001 and 1002 have their usual meaning.
- The list is a long question: `GET /api/machines?known={tag}` is answered when the list differs from
  the one with this tag, or after 25 s. It answers 401 as soon as the session ends.
- Rights are read again when a client opens a machine and every 10 minutes. Removing a machine or
  ending a session also closes the sockets at once.

### Inner layer, inside the Noise session

| Stream | Content |
|---|---|
| `main` | Today's `ClientFrame` and `ServerFrame` JSON, length-prefixed, cut into frames |
| `terminals` | Terminal output and the reply to `TerminalAttach`, so a snapshot still precedes its changes |
| `http` | One per request: upload, attachment, project icon, workspace media, session, logout |
| `watch` | What needs the user, for notifications (see ANDROID.md) |

- `http` requests run in process against an axum router that has the requests above and
  nothing else, with the device attached by the session instead of a cookie. Any other method or
  path, such as `/mcp`, `/api/pair` or `/api/call`, answers 403.
- The head of a request is JSON, `{"method", "path", "content_type"?}`, with the query in `path`.
  The head of an answer is `{"status", "content_type"?}`. Unknown fields are ignored. An error
  answers with an `RpcError` as its body, as over HTTP.
- In the handshake, a device that pairs says its name and a machine always says its own, both as
  plain UTF-8 text.
- Such a client is never "on this machine", so `EditorOpen` stays unavailable.
- A phone that only waits for notices says `watch` in the `about` of its proof. It gets no `Hello` and no
  changes, only the JSON `WatchFrame`s of `crates/proto` on `watch`, and it may send nothing: a message
  from it closes its circuit.
- An answer to a request may say `within_ms`, how long after the opening of its connection it still counts.
  The phone uses it so that nobody on the way can hold back an approval and deliver it later.
- Only the machine speaks on `terminals` and `watch`. A client says everything on `main`: a frame
  on another lane closes its circuit.
- The sender picks `terminals` first, then `main`, `watch`, and the `http` streams in turn. One of
  these that has let 8 frames of others pass while it waited goes next. So a command that prints
  faster than the link carries stops neither the messages, nor the notices, nor a download.
- A request starts with a frame of its own type, and requests start in the order of their numbers.
  One that waits for the window holds back the new ones behind it. A start out of order closes the
  circuit: it could otherwise be taken for the rest of a finished request and lost in silence.
- When the machine has sent its whole answer, the request is over. It may answer an upload before
  its end, for instance to refuse it: the rest is dropped and a `RESET` tells the client to stop.
- 256 resets may wait for a peer that grants no credit. One more closes the circuit.
- Only `http` has a window of its own: 128 KiB shared by all requests of a circuit. It stays
  fixed, see the measures below. A request that is neither read nor given up ends up stopping
  the others.
- The machine accepts or refuses the device inside the session. A relay cannot claim that a
  device was revoked; it can only close the circuit. A revocation also drops the commands that had
  arrived and were not read yet.
- When a client stops reading, the credit runs out and the hub's `Lagged` path takes over. The
  machine adds nothing to a lane on which 128 KiB wait. Terminals are told when theirs is full and
  skip old output, so they never hold back the messages behind them.
- An answer over 8 MiB is replaced by an error, since a circuit cannot carry it. A page of a
  conversation stops at 5 MiB and says that there is more. A picture of a project that is too large,
  from about 6 MiB, shows as a file that cannot be displayed; directly, the limit is 10 MiB.
- The client refuses to send a message over 8 MiB itself, so only that call fails.
- The access of a device is read again when its circuit is registered and every 10 minutes.
  When it changed, the circuit closes and the client comes back with the new one.
- A logout is answered by the refusal `NotApproved`: the device is gone before its answer can leave.
- A key that pairs again replaces its older approval, whose circuits close.
- No compression inside the session: it would mix secrets with text an attacker may choose.

### Limits

32 circuits per machine, 64 streams per circuit, 8 MiB per message, 20 MiB per attachment, 20 machines per account by default, 160 client sockets per account on Connect. A handshake has 10
seconds. At most 8 are unfinished at once for each address on `/peer` and for each account
through Connect. The two are counted apart, so one cannot use up the other.

When the socket of `/peer` comes from this machine with an `X-Forwarded-For`, it is a proxy or a tunnel:
the 8 are then those of the last address in that header, and the proxy has 64 for all its visitors.
A proxy on another machine counts as one address, since nothing tells it from a visitor who invents
the header. Its visitors share the 8.

On `/peer`, a socket without an open circuit counts as an unfinished handshake, even if it has said
nothing, and is closed after 10 seconds of that. The machine also adds up, for each device, the
messages that are not whole yet (`Circuit::assembling`) and closes circuits above 16 MiB: they are
the only memory that neither an event nor the credit shows. Messages that wait for the calls before
them count in the same sum, so a device whose calls are stuck cannot fill the memory either.

### Heartbeat and reconnection

- Both ends ping every 20 s. Any received byte counts as life, and 45 s of silence ends the
  socket. A busy slow uplink can delay a pong by more than 10 s.
- The machine compares wall time with monotonic time every 5 s. A jump of more than 15 s
  means it slept: it pings at once and gives up after 3 s. The page does the same when it
  becomes visible.
- Reconnection waits 0.5 s, doubling to 10 s, with random spread. A link that lasted 10 s resets
  it. The machine is not told about network changes: it notices them by the silence.
- The newest socket of a machine replaces the older one. `HELLO` carries a random id per
  process start. A machine that is replaced by another id has a copy of its identity somewhere: it
  says so and tries again every 5 minutes. When it then replaces the copy, the copy says the same.
- A machine that was removed, or whose version does not fit, also tries every 5 minutes, and says
  what to do. It never stops for good.
- Nothing is replayed. A new circuit gets a fresh `Hello`, subscribes again and resumes
  terminals by offset, as the client does today. `MessageSend` is safe to repeat thanks to
  `client_key`. Interrupted uploads and downloads start again.

### Versions

One client serves machines of several ages, so versions are a range (`proto/src/version.rs`):

- `Hello` and `SessionInfo` carry `protocol` and `oldest_client`. The client has `OLDEST_SERVER`.
  Outside the range, the screen says which side to update.
- Promise: a client works with machines up to two minor releases older, and with newer ones
  until `oldest_client` moves.
- Fields added later have a default. A list or struct that a client sends back whole
  (`ProjectUpdate`, `ScheduleSave`) would reset them: the server must take a missing new field as
  "unchanged", so make it an `Option`.
- Enums that clients receive have a value for what they do not know, marked `#[serde(other)]`,
  which works on plain enums as well as on tagged ones. It is a neutral value when the enum has
  one (`ToolKind::Other`, `ErrorCode::Internal`), the least one for `Access` (`ReadOnly`), and
  otherwise `Unknown`. `Unknown` cannot be serialized, so it is never sent back. An unknown item
  shows "Update to see this step". The value must be the last of its enum.
- A server refuses a call that holds an unknown value (`Call::check`), and the store refuses to
  read one: `Unknown` is for clients only.
- `SettingsSave` sends only what changed, as a JSON merge patch (`SettingsPatch`). An older client
  therefore leaves alone the settings it does not know, at every depth. An older server refuses a
  setting that it would lose, and names it.
- `proto/tests/recorded/3.json` holds what a server of protocol 3 sends. Tests read it with an
  invented value in every enum and an extra field in every struct. Add one file per released
  protocol, and never edit an old one.
- The versions offered by both sides, the purpose (pairing or connection) and, for a
  connection, the machine's key are in the Noise prologue. A device that pairs does not know
  that key yet: it receives it encrypted under the code. If Connect changes the offer to force an old
  version, the handshake fails.
- Both `OPEN` frames may end with bytes that this version does not know. They are in the prologue
  too, so a relay cannot hide from an old peer what a later one added. Only the name of the
  machine is left out, because Connect uses it.

## The web client under one origin

- Connect serves the static client for every path except `/api/*`, `/link/*` and `/healthz`.
  Only the client reads `/m/{machine}/…`. A `<meta>` tag tells the page that Connect serves it.
  The page to add a machine is `/add`, since `/link/*` is for sockets.
- The client is written against a `Link` trait: `Direct` (today's cookie, `/ws` and `/api`),
  `Peer` (this document) and `Native` (the Android app).
- **Connect serves no content of a machine.** The client fetches it through an `http` stream.
  It chooses the type itself: a short list of picture types becomes a `blob:` URL for `<img>`,
  anything else is `application/octet-stream` with a download name. No blob opens as a page.
  Project icons are shown by `<img>` from a `data:` URL, because an SVG may hold script and
  browsers refuse to open such a URL as a page. This holds for `Direct` too, so every link shows
  files in the same way (`web/src/net/content.rs`).
- The policy is the one of `crates/assets`, with its `form-action 'none'` and `base-uri 'none'`.
- The session cookie is `__Host-rustycrew_connect`, `HttpOnly; Secure; SameSite=Strict`. It gives
  the machine list and the right to open circuits, and nothing on a machine. A second one,
  `__Host-rustycrew_browser`, only says that this browser signed in before (see below).
- Every write and every WebSocket upgrade requires the `Origin` to be the configured address.
  `/link/*` accepts no `Origin` only with a bearer token.
- `/peer` refuses every request that has an `Origin`. Browsers do not apply the same-origin
  policy to WebSockets, and only the native app connects there.
- A machine belongs to one account. Another account's machine answers the same 404 as one
  that does not exist.

Several machines: one opens at a time, with a switcher in the sidebar header. One merged sidebar
comes later, see the end. Drafts, open panels and the rest that the page remembers are stored under
the public key of the machine; only the look and the shortcuts are common to all.

## Identity and keys

**Connect account.** Name (ASCII, so that none looks like another) and password: Argon2id, 12
characters at least. Sessions are random 256-bit tokens stored hashed, ended after 30 idle
days. No e-mail is needed: the owner creates a one-hour reset link for a member, and
`docker exec … /rustycrew-connect reset-owner` prints a code for the owner, who chooses a new
password with it at `/reset`, once and within an hour.
A stolen account shows names and times and allows denial of service. It does not open a machine.

Sign-in attempts are slowed per account (10 at once, then one a minute) and per address (30, then
one every 20 s; an IPv6 address counts by its /64), and per IPv6 /48 (120, then one every 5 s). A
browser that signed in before carries a random cookie with an allowance of its own, so someone who
knows the name cannot lock the owner out. A new password forgets those browsers and ends the other
sessions. At most two password hashes run at once, behind a short queue that keeps places for the
browsers that signed in before. The client address is read from the right end of `X-Forwarded-For`,
at the first hop that is not a trusted proxy.

**Machine.** An X25519 key and a Connect token, in files of mode 0600 in the data folder. When the
token cannot be read, the machine works without Connect and says to link it again.
Connect stores the hash of the token. The public key is the machine's identity for clients.

**Device.** One ECDSA P-256 key per approved machine, made at pairing and deleted with it.
In a browser it is a non-extractable WebCrypto key in IndexedDB, stored under the machine's
public key, so reinstalling Connect at the same address does not lose approvals. On Android it is in the Keystore.
The machine keeps the public key in its `devices` table: device list, access, idle limit and
revocation work as today.

**Pairing.** `Noise_NXpsk0_25519_ChaChaPoly_BLAKE2s`, with a key derived from the 12-character
code (60 bits) that `rustycrew pair` already makes. The machine tries its unexpired codes.
The machine's answer carries its public key and proves that it holds the private one, so nobody can
pair under the key of another machine. The device then gives its own public key, signs the
handshake hash, and pins the machine's key once it is accepted. A browser stores its key before it
sends the proof, so that a page closed at that moment leaves no approval without a key. If the client already has an
approval for that key, it asks before replacing it. Connect never sees the code, and finding it within its 15 minutes
takes about 10^15 guesses per second. When a machine is added, the code is in the link, after `#`:
8 characters that name the request to Connect and 12 that the page keeps.

**Every later connection.** `Noise_NK_25519_ChaChaPoly_BLAKE2s` against the pinned key, then
the device signs the handshake hash. Each connection has new session keys.

**Revocation**

| Action | Effect |
|---|---|
| Revoke a device on the machine | At once. Its sockets close, as today. Offers to remove the devices it approved |
| Sign out of Connect | The device stays approved on machines |
| Sign out and forget this browser | Also deletes its keys and drafts, after a confirmation |
| Unlink on the machine | At once, even when Connect is down |
| Remove a machine in Connect | At once. LAN and Tailscale access is untouched |
| Disable a member | At once: sessions, circuits and links close |
| Delete a member | At once: the same, and the account and its machines are gone from Connect |

## What a compromised Connect server can do

This also describes what the person who runs Connect can do to the members they invite.

| It can | Browser | Android app |
|---|---|---|
| See account names, machine names, addresses, times, sizes | Yes | Yes |
| Cut or slow connections, hide a machine, show a false one | Yes | Yes |
| Read recorded or passing traffic | No | No |
| Learn the account password when it is typed | Yes | Yes |
| Approve its own device, or pose as a paired machine | Not by itself | No |
| Serve a changed page that uses the browser's key and reads codes typed in it | **Yes** | No, the client is in the APK |
| Run commands on a machine | **Yes**, once an approved full-access browser opens the page | No |

**In a browser, encryption protects against a stolen database or backup, against logs and
against an intruder who only listens. It does not protect against someone who changes the
page that Connect serves.** Such a page has the shell of every machine on which that browser
has full access. The encryption is kept because it closes the passive cases, and because the
app needs the same code, where the protection is real.

**If Connect was compromised while a full-access browser was used, treat the machines it opened
as compromised.** Revoking the browser is not enough: the page may have approved another
device, or changed anything through a terminal.

What reduces the risk is a setting of each machine, "Browsers through Connect": Full access
(default), Watch only, or Blocked. It is in Sharing & access, and `rustycrew connect browsers
[full|watch|off]` does the same, also while the server is stopped. The machine enforces it.

- A browser approved with full access is held to that level at once: its circuits close, and those that
  come back get what the rule leaves. With Full access again, it has what it was approved for.
- A browser says that it is one when it pairs, by a second line `browser` after its name, and the
  machine remembers it (`ClientKind::ConnectBrowser`). Only an honest page says so. The machine
  cannot verify that a new device really is the app, so a code typed into a changed page would defeat
  the rule. With Watch only or Blocked, `rustycrew pair` therefore says to type the code in the app or
  on the machine's own page, never on a page of Connect.
- With Blocked, codes kept away from web pages and only the app in use, a compromised Connect
  cannot run a command.

This setting and the Connect address are not in `Settings`. They have their own table and
calls, so that no other save can change them, and only a full-access device can.

| Threat | Answer | What remains |
|---|---|---|
| Stolen Connect database | Tokens hashed, Argon2id, no session keys | Names, addresses, times |
| Stolen account password | Approval on the machine | Names, denial of service |
| Stolen approved device | Revocation on the machine | Full use until revoked |
| Someone opens the machine's link first | The terminal names account and browser, and asks | A user who says yes without reading |
| A link sent by an attacker to add *their* machine | Warning on the page, "(2), added today", never opened by itself | A user who works on the wrong machine |
| Hostile machine in one's account | It cannot pair under another machine's key. No served content, client-chosen types, policy, limits | False text on screen |
| Another member | Every query takes an account, same 404 | A bug, covered by tests |
| Strangers where registration is open | Off by default, the limits above, no page that lists or checks names | A crowd can use up the tries of everyone for a while |
| Setup race on a new server | Code only in the log | Anyone who reads the log |
| A web page that opens `/peer` | Refused for its `Origin` | None known |
| Traffic kept for a future quantum computer | Not covered: X25519 is classical | Stated |

## Data

Connect, `/data/connect.sqlite`, one writer thread:

- `accounts(id, name, password_hash, role, disabled_at, created_at, last_seen_at)`
- `activity(day, account_id)`: the days an account was used, kept for 30 days
- `sessions(id, token_hash, account_id, name, created_at, last_seen_at)`
- `browsers(token_hash, account_id, last_used_at)`: those that signed in before, for 180 days
- `invitations(id, hash, account_id, created_by, created_at, expires_at)`: a new member, or a reset when an
  account is given
- `machines(id, account_id, name, public_key, token_hash, version, added_at, last_seen_at)`
- `settings(key, value)`: machines per account, registration and the legal notice, which the owner
  changes in the settings page, hash of the setup code, hash and end of the reset code, date of a restore

Link requests, circuits, presence and the counters of the limits are in memory. Sign-ins, new and
deleted accounts, links and refusals are log lines, with the address of the visitor. Expired
sessions, browsers, links and activity are deleted at the start and every hour.

Machine: `devices` gains `public_key`, `client_kind` and `approved_by`, and `token_hash` becomes
optional: a device has one or the other. `approved_by` stays when that device is gone, so that
`rustycrew devices revoke` can name what it had approved. `pairings` gains `psk`, deleted with the row.
`machine.key` in the data folder is the private key. A damaged one stops the server and is never
replaced, since every phone would take the machine for another. The `connect` table holds the address and
the name of the account and the id that Connect gave the machine. The rule for browsers is in
`connect_rule`, apart, so that it outlives the link. The token is in a file of
its own, `connect.token`, that only the user can read. Unlinking deletes both.

## Deployment

[`crates/connect/Dockerfile`](../crates/connect/Dockerfile) builds the image: one program on a
distroless base, run by an unprivileged user, with its data in `/data`.
[`crates/connect/compose.yaml`](../crates/connect/compose.yaml) is an example with one volume and
one domain.

Each release also has a ready image, `ghcr.io/turoyt/rustycrew-connect`, tagged with the version and
`latest`, so that a small server does not have to build it.

| Variable | Default | |
|---|---|---|
| `RUSTYCREW_CONNECT_URL` | none | Required. The address that people open. `http://` works for `localhost` only |
| `RUSTYCREW_CONNECT_TRUSTED_PROXIES` | loopback and private addresses | Addresses and networks, with commas |
| `RUSTYCREW_CONNECT_LISTEN` | `0.0.0.0:8080` | |
| `RUSTYCREW_CONNECT_DATA` | `/data` | A folder mounted there must belong to user 65532 |

- There is no secret to set. `RUSTYCREW_CONNECT_TRUSTED_PROXIES`
  replaces the list for a proxy elsewhere. A wrong list weakens the
  limits per address, nothing else.
- Traefik, Dokploy included: add the domain with container port 8080. No published port.
- Caddy closes WebSockets each time its configuration is reloaded. Set `stream_close_delay`
  on the `reverse_proxy`, or accept a reconnection of a few seconds.
- nginx: the usual `Upgrade` and `Connection` headers, and `proxy_read_timeout 15m` on
  `/link/`. Its default of 60 s cuts phones that wait in the background.
- A proxy that keeps unused connections to Connect for 150 s or more can meet one that Connect is
  closing. Traefik (90 s) and Caddy (2 min) are below that by default.
- Uploads travel inside the WebSocket, so limits on body size do not apply.
- Backup: `docker exec CONTAINER /rustycrew-connect backup - > connect.sqlite`.
  Restore: `docker exec -i CONTAINER /rustycrew-connect restore - < connect.sqlite`, then restart. The
  backup is checked at once and waits beside the database until the restart, since a file cannot be
  replaced under a running server. A restore ends every session and tells the owner to check members and machines, since those removed after
  the backup are back.
- If all is lost, install again at the same address and link the machines again. Approved
  devices stay approved.
- One instance only.

## New dependencies

| Crate | Reason |
|---|---|
| `snow` | Noise, with pure Rust primitives, also on wasm32. It does not erase its keys, so `peer` wraps its primitives to do it. The chaining key of a handshake stays in freed memory, and the keys of that session can be computed from it |
| `p256` | Verifies device signatures |
| `hkdf` with `sha2` | The pairing key, from the code |
| `tokio-tungstenite` with `rustls` and `rustls-platform-verifier` | The outbound socket. Uses the system's certificates, so a private authority works |
| `argon2` | Passwords |
| `ipnet` | The networks of the trusted proxies |
| `url` | Checks the address that Connect is given |

## Tests

- `peer`, without a network: a frame at the limit and one byte over, a message cut at every
  byte, altered, repeated and reordered frames, credit at zero, unknown types, wrong, used and
  expired codes, wrong pinned key, changed version offer. The decoder is fuzzed.
- A hostile relay that swaps keys, replays the first message or joins two sessions: each fails.
- Flow: a 20 MiB download on a simulated 5 Mbit/s, 80 ms link while typing. The 95th percentile
  of terminal echo stays under 400 ms. A client that stops reading does not slow another.

  | Simulated, 5 Mbit/s behind a relay | Echo, median | Echo, 95th | Download |
  |---|---|---|---|
  | 80 ms round trip, nothing else | 101 ms | 101 ms | |
  | 80 ms round trip, 20 MiB download | 194 ms | 216 ms | 4.8 Mbit/s |
  | 80 ms each way, 20 MiB download | 206 ms | 235 ms | 4.3 Mbit/s |
  | 80 ms round trip, one 8 MiB message on `main` | 345 ms | 402 ms | |

  The last line is the cost of giving `main` no window: an echo waits behind the circuit's credit.
- Link: Connect killed during a turn, half-open socket, sleep (paused clock), a machine
  that reconnects ten times in a row, two copies of one identity, 200 machines returning together.
- Memory: readers that never read, on every circuit of one account. Other accounts keep working.
- Isolation: two accounts call every route and circuit with each other's ids. A new route
  without that test fails CI.
- Versions: an invented value in every enum and an extra field in every struct of `Hello`.
  Recorded frames of the two previous releases.
- Revocation during a blocked write, a running call and a handshake.
- Real Caddy, Traefik and nginx in containers: one idle hour, one upload, one reload.
- Browser (`crates/cli/tests/e2e/browser.rs`), with both programs and a headless Chrome: link and
  approve, open, thread, a large picture both ways, diff, terminal, machine offline and back,
  revocation, wrong and right codes, the rule for browsers, the switcher, sign out and forget. The
  tests need `trunk build` first, and pass over themselves without it or without Chrome, unless
  `RUSTYCREW_BROWSER_TESTS` is set. `RUSTYCREW_BROWSER_PICTURES=DIR` keeps pictures.

## Steps

Sizes count lines with tests: S under 600, M 600 to 1,500, L 1,500 to 3,500.

| Step | Needs | Delivers | Existing files touched | Size |
|---|---|---|---|---|
| C1 | | Version range, `Unknown` values, partial `SettingsSave`. Fewer "reload the page" screens | `proto/src/*`, `server/src/{http.rs,http/socket.rs,api/settings.rs,api/mod.rs}`, `web/src/{net/mod.rs,settings/save.rs,state,thread,notify.rs}` | M |
| C2 | C1 | `peer`, device keys, `/peer`. Nothing visible; ready for the app | `server/src/{http.rs,http/*,auth.rs}`, `store/src/{access.rs,schema.rs}`, `proto/src/auth.rs`, `cli/src/devices.rs`, `Cargo.toml` | L |
| C3 | C1 | `Link` trait in the web client, attachments and icons through it, no attachment opened as a page. Same behaviour otherwise | `web/src/{net/*,pairing.rs,composer/{upload,attachments}.rs,thread/{message,queue}.rs,sidebar/icon.rs}` | M |
| C4 | C2 | `rustycrew-connect`: setup, sign-in, `connect link`, machine list with online state, image | `server/src/{assets.rs,lib.rs,api/mod.rs}`, `server/build.rs`, new `server/src/connect/`, `store/src/schema.rs`, `proto/src/rpc.rs`, `cli/src/{main.rs,service.rs}`, `web/src/{app.rs,router.rs,settings}`, new `web/src/connect/` | L |
| C5 | C3, C4 | Open a machine through Connect: the whole app, pairing, revocation, rule for browsers, switcher | `server/src/{auth.rs,connect/}`, `web/src/{net/,router.rs,pairing.rs,prefs/storage.rs,composer/draft.rs,settings/devices.rs,layout/sidebar.rs}`, `cli/src/pair.rs` | L |
| C6 | C4 | Invitations, member reset, disabling a member | `connect` and `web/src/connect/` only | S |

Order over both documents: C1, then C2 and C3, then A1, C4, C5, A2, A3, A4, A5, C6.

What can be written in parallel:

- C2 and C3 share no file.
- After C2: A1 (once C3 is done too) and C4. They share only the root `Cargo.toml`.
- Inside C4, the accounts and sign-in half needs nothing from C2 and can start after C1.
- C6 and A2 to A5 once their needs are met, except that A2 and A3 both change the app's screens.

## Later

- **The list of all machines in the Android app.** The app holds one session for its page today.
- One socket for the sessions of all machines: it already carries several circuits.
- Passkeys for the Connect account. They would not protect machines, which approval already does.

## Choices and what was rejected

| Rejected | Reason |
|---|---|
| Proxying each machine under a path, with cookies | Its responses would run in Connect's origin, and Connect would read everything |
| Loading each machine's own client | Safe only with one origin per machine, so a wildcard certificate |
| QUIC, WebTransport | Ordinary proxies do not carry UDP to the container |
| WireGuard | A browser cannot speak it |
| yamux | No priorities, and the page needs the code without tokio |
| Codes shown by the new device and typed on the machine | A second flow for the same result, and it makes people approve a code that a changed page shows |
| Comparing short fingerprints | A relay can search for matching keys in advance, and people skip the check |
| Typing the 8 characters even when the link was opened | Someone who sends a link can send the characters too, and it breaks the QR code |
| Asking for each machine again after a restore | Machines protect themselves by approval; a warning is enough |
| One key per device for all machines | Saves nothing, and forgetting one machine could not delete it |
| OPAQUE for passwords | Connect serves the page that reads the password |
| Publishing hashes of the page | The server can send another page to one chosen visitor |
| Recovery codes, audit page, stored notices, adaptive window, daily key change | More to keep than they bring; `reset-owner`, log lines and new keys at each connection do |

Verified: the whole test suite of `peer` passes on the host and in wasm32 under Node. It only
type-checks for Android. The flow figures come from a simulation, not from a real network.
Nothing else here was built or measured.
