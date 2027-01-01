---
title: Dictation
description: Speak a message instead of typing it, with your own OpenRouter key. What it costs, what leaves the computer, and where the microphone works.
group: Work
order: 17
---

# Dictation

You can speak a message instead of typing it. The words appear while you talk, and go into the
message field at each pause.

Dictation is off until you give RustyCrew a key of [OpenRouter](https://openrouter.ai). OpenRouter
charges the owner of that key.

## Set it up

1. Make a key on [openrouter.ai](https://openrouter.ai/settings/keys). A spending limit on the key is
   a good idea.
2. In **Settings > General > Dictation**, paste it and press **Save key**.

The key stays on the machine of RustyCrew, in `openrouter.key` in the
[data folder](settings-and-data.md#the-data-folder), readable by your user only. No page, no app and
no paired device gets it back: they only learn that there is one. Agents run as your user, so an
agent with full access could read the file, as it can read your other keys.

## Speak

Press the microphone under the message, or `Ctrl+Alt+M`. Speak, then:

- **Done**, the microphone or `Ctrl+Alt+M` again keeps the words.
- **Cancel** or `Escape` takes back what this dictation wrote, unless you changed the message since.
- **Enter** or the send button sends the message once the last words are in.

You can type while you dictate: the words go where the caret is.

One dictation runs at a time for the whole server. It ends by itself after 15 minutes, or after a
minute without anybody speaking. A device that can only read cannot dictate.

## Models and prices

| Model | What it does | Price at OpenRouter, December 2026 |
|---|---|---|
| `elevenlabs/scribe-v3-live` | Writes while you speak. The default. | $0.22 an hour of connection, silence included |
| `elevenlabs/scribe-v3` | Writes each piece after a pause. Used when the live model fails. | about $0.20 an hour of sound |

Prices change: the pages of the models on openrouter.ai have today's. **Get the list** reads the
models that OpenRouter offers now. For live dictation, RustyCrew speaks the protocol of the
ElevenLabs Scribe models only, so only those are listed. Any speech-to-text model can write the
pieces.

The live part of OpenRouter is still marked as alpha. When it does not answer, or the account has too
little credit for a live session, RustyCrew cuts the sound at pauses and has each piece written
instead. The composer then says so.

## What leaves the computer

This is the one case where RustyCrew calls a service of the internet by itself. It does so only when
a key is saved, and only when you press something:

- **The microphone**: the sound goes from your browser to your RustyCrew server, and from there to
  `openrouter.ai`, which hands it to the company that runs the model. Nothing is called before the
  first sound, and the connection closes when the dictation ends.
- **Get the list** in the settings: the server asks `openrouter.ai` for its models, with your key.

RustyCrew keeps no recording. What OpenRouter and the company of the model keep is set by their
terms and by the privacy settings of your OpenRouter account.

## Where the microphone works

| Where | Works |
|---|---|
| A browser on the machine itself (`localhost`) | yes |
| A browser on another machine, over HTTPS, for instance through Connect or `tailscale serve` | yes |
| A browser on another machine, over plain `http://` | no: browsers give no microphone to such a page |
| The Android app | yes, after Android asks you once |
| The iPhone and iPad app | meant to, after iOS asks you once; not tried yet |
| The desktop window | see below |

The desktop window allows the microphone for its own pages. It uses the web view of the system:
WebKitGTK on Linux, WebView2 on Windows. On Linux, recording also needs the GStreamer plugins of your
distribution (`gst-plugins-good` and `gst-plugins-bad`). Recording in the desktop window has not been
tried with a real microphone yet. A window that shows a server over plain `http://` on another
machine has no microphone, like a browser.
