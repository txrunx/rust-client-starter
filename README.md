# Rust Client Starter

A ready-made client dashboard written in Rust. Change one settings file and you have a branded site with sign-in, roles, an uptime monitor and a page change tracker.

![The uptime page](docs/uptime.jpg)

## What's included

- **Sign-in and roles:** viewer, editor and admin.
- **Branding:** name, logo, colours and time zone, all in `client.toml`.
- **Uptime monitor:** checks websites and ports on a schedule, keeps history, and lists outages. It is inspired by Uptime Kuma and written from scratch.
- **Page change tracker:** reads web pages on a schedule, keeps versions and shows what changed. It can watch one part of a page, ignore noisy lines, and alert only on certain words. It is inspired by changedetection.io and written from scratch.
- **Alerts:** one setting for all apps. Slack, Discord or any JSON webhook.
- **Public status page** at `/status`. It never shows addresses or error details.
- **JSON API** under `/api` for everything the pages do.

![A price change found by the tracker](docs/changes.jpg)

It is one program with one database file. The pages are HTML and CSS made by Rust, with no JavaScript.

## Run it on Windows

You need [Rust](https://rustup.rs) and nothing else. The first build downloads the right toolchain and takes a few minutes.

```powershell
cargo run --release
```

Open <http://127.0.0.1:8080> and create the admin account.

## Run it on Linux

The Linux build has not been tested yet. It needs a C compiler, `pkg-config` and the OpenSSL headers.

```sh
RUSTUP_TOOLCHAIN=stable cargo run --release
```

## Set it up for a client

1. Copy this repository.
2. Edit `client.toml`: name, colours, time zone, and which apps are on.
3. Replace `branding/logo.svg`.
4. Start it and create the admin account **before** the site is reachable from the internet. Until then, the first visitor could create it.
5. Put it behind a web server that provides HTTPS, pass on the original `Host` header, and set `secure_cookies = true`.

Back up the `data` folder while the program is stopped. It holds everything.

## Know the limits

- The change tracker reads the page as the server sends it. Pages that JavaScript builds in the browser, or that need a sign-in, can't be tracked yet.
- The change tracker refuses addresses inside your own network unless you set `allow_private_addresses = true`. The uptime monitor can reach them, but it only reports whether a check passed. Give the editor role only to people you trust.

## Add another app

1. Create a folder in `src/apps`, using `changes` or `uptime` as the example.
2. Add its switch to `Apps` in `src/config.rs`.
3. Add its menu entries in `src/apps/mod.rs` and its routes, tables and jobs in `src/main.rs`.

Sign-in, roles, branding, forms, alerts and the database are shared. [ROADMAP.md](ROADMAP.md) lists what comes next.

## Test it

```powershell
cargo test
```

The tests start the real server against a fake website and a fake webhook.
