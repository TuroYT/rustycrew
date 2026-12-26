---
title: The built-in browser
description: Look at your site next to the conversation, use it together with the agent, and send it what you see.
group: Work
order: 16
---

# The built-in browser

The right panel can show web pages, next to the files and the terminals. You and the agent of the
thread share them: each sees what the other opens and does.

The browser runs on the computer of the server. That is why `localhost:5173` works in it from your
phone too, while the same link in the phone's own browser would lead nowhere.

## What it needs

One of these on the computer that runs RustyCrew: Google Chrome, Chromium, Microsoft Edge or Brave.
RustyCrew downloads none. It starts the first one it finds, without a window and with a profile of its
own, so your bookmarks, passwords and sessions are not in it. To use another program, write its path in
**Settings > General > Browser program**.

The browser starts with the first page and stops 5 minutes after the last use. Expect around 400 MB of
memory while it runs.

## Open a page

Press **+** in the right panel and choose **Browser**, or `B` in an empty panel. Type an address or
words to search for. An empty page lists the servers that the terminals and the agent of the thread have
started: press one to open it.

Links to `localhost` in messages open here too. In a terminal, use `Ctrl`-click (`Cmd` on a Mac) or
**Open link** in the menu. **Settings > General > Links to localhost open in** sends them to your own
browser instead.

The menu at the end of the bar has:

- **Page size**: fill the panel, a phone or a tablet.
- **Zoom** and **Dark appearance**, which is what the page is told about the system.
- **Add a screenshot to the message**.
- **Pick an element for the message**: press a part of the page. Its selector, its text and a picture
  of it go into your message.
- **Open in your own browser**.

`Ctrl+C`, `Ctrl+X` and `Ctrl+V` work between the page and your own clipboard. On a touch screen, the
keyboard button in the bar brings up the keyboard.

## The agent and the page

An agent can open pages, read them, press, type, scroll, run a script and read the console. Ask in plain
words: "Open the dev server and check that the form refuses an empty name." It sees the pages of its
own thread and no others.

While it uses a page, a line says so. **Take control** stops it from acting there until you press
**Give back**. It can still look.

- Whether it asks you first depends on the [permission mode](threads.md#permission-modes), as for its
  other tools.
- In plan mode it can look at a page that is open but not open one or act on it.
- It can open addresses of this computer and of the internet. An address of your local network is refused,
  unless you opened that machine in the same tab yourself.

What a page says is given to the agent with a note that it comes from a stranger. That lowers the risk that a page
gives it orders, and does not remove it. To keep agents out, turn off **Agents may use the browser** in
**Settings > General**, or for one project in **Settings > Projects**.

## Good to know

- All threads share one profile. Signed in to a site in one thread, you are signed in for the agents of the others.
- The pages close when the server restarts. Cookies stay.
- Downloads are refused, and the page says so. Open the page in your own browser to get the file.
- There is no sound, and no camera or microphone.
- Devices that may only read see no pages.
- Through RustyCrew Connect it works as well. On a slow connection, the picture gets coarser while the page
  moves and sharp again when it rests.

Not in this version: recordings, taking over the cookies of your own browser, several profiles, and a
floating window.
