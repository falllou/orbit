<img src="assets/logo/logo.svg" width="96" alt="ORBIT logo: a small white character with two eyes, rising from a blue wave">

# ORBIT

*[Version française](README.fr.md)*

**The control centre of your Windows PC. Everything revolves around it.**

ORBIT is a free island for Windows, written in Rust. It sits at the top of the screen, stays out of the way, and opens under the pointer with your music, notifications, files, calls and coding agents. It can also bring its own taskbar, Start menu, desktop widgets and moving wallpapers.

![Six states of the open island: home, a coding agent at work, a permission request, notifications, a call, an incoming call](docs/island.png)

## What it does

- **Island:** what is playing, notifications, clipboard history, a shelf for files, quick settings, calendar and reminders, screenshots and screen recording. It hides in full screen.
- **Win+V:** searches everything you copied, and Enter pastes it where you are writing.
- **Coding agents:** follows Claude Code and Codex step by step. You can allow or refuse what Claude Code asks for, but Allow only appears when the whole request is on screen. When it offers choices, they become buttons and your answer goes back to it.
- **Calls:** answer, mute and hang up in the call apps of the PC, such as Discord, WhatsApp or Teams.
- **Desktop widgets:** weather, clocks, load of the PC, tasks, photos, currencies and more.
- **Taskbar and Start menu:** its own, off until you turn them on. The ones of Windows come back when ORBIT stops or crashes.
- **Also:** Alt+Tab with live windows, animated wallpapers, a page to send files to and from your phone, 18 themes, and ambiences that change the whole look in one click.

The interface is in French and in English, after the language of Windows.

![Desktop widgets: weather, moon, sun, wind, world clock, flip clock](docs/widgets.png)

![Widgets in the taskbar](docs/taskbar.png)

*The pictures show made-up content.*

## Install

You need Windows 11 on a 64-bit Intel or AMD processor. Windows 10 has not been tested.

1. Download the `.exe` from the [releases](../../releases).
2. Open it. The program is not signed, so Windows may show a warning first.
3. ORBIT offers to install itself for your account, without administrator rights.

ORBIT can tell you when a new version is out, and update itself on a click: it asks you first, once. Opening a newer version by hand updates it too. Uninstall it from its own settings, on the About page, or from those of Windows, like any app. Only one option asks for an administrator: turning off the Start menu or the search of Windows.

## Privacy

There is no account, no telemetry and no server of ours. Your settings stay in `%APPDATA%\ilot`, and the clipboard history is encrypted there for your Windows account.

A feature uses the network only once you turn it on or set it up. Depending on what you choose, ORBIT talks to LRCLIB (lyrics), Open-Meteo (weather), Frankfurter and CoinGecko (prices), Alpha Vantage (stocks, with your key), GitHub (new versions, activity), Bluesky, Mastodon, Twitch, YouTube, Cloudflare (speed test), and the calendars and sites you add.

## Build

With [Rust](https://rustup.rs) on Windows:

```
cargo build --release
```

From Linux, with the `mingw-w64` package:

```
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

`cargo test` runs the tests on both. Run the program with `--portable` to try it without installing it. To help, read [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Copyright (C) 2026 The ORBIT authors

ORBIT is free software under the [GNU General Public License, version 3](LICENSE). It comes without any warranty. The libraries, fonts and icons it uses keep their own licences, listed in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).

ORBIT is an independent project, inspired by other island apps for the desktop and written without their code, except for a small part of [Smooth](https://github.com/fursonek/smooth), under the same licence and credited in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). It is not affiliated with them, nor with the companies whose apps and services it works with.
