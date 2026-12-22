# Rust Client Starter

A ready-made client dashboard written in Rust. Change one settings file and you have a branded site with sign-in, roles and a working uptime monitor.

![The uptime page](docs/uptime.jpg)

## What's included

- **Sign-in and roles:** viewer, editor and admin.
- **Branding:** name, logo, colours and time zone, all in `client.toml`.
- **Uptime monitor:** checks websites and ports on a schedule, keeps history, and lists outages. It is inspired by Uptime Kuma and written from scratch.
- **Alerts:** Slack, Discord or any JSON webhook.
- **Public status page** at `/status`. It never shows addresses or error details.
- **JSON API** under `/api` for everything the pages do.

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

Editors can make the server contact any address it can reach, including ones inside your network, so give that role only to people you trust.

## Add another app

1. Create a folder in `src/apps`, using `uptime` as the example.
2. Add its switch to `Apps` in `src/config.rs`.
3. Add its menu entries in `src/apps/mod.rs` and its routes in `router` in `src/main.rs`.

Sign-in, roles, branding, forms and the database are shared. [ROADMAP.md](ROADMAP.md) lists what comes next.

## Test it

```powershell
cargo test
```

The tests start the real server against a fake website and a fake webhook.
