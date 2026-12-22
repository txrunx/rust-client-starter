![The uptime page](/docs/uptime.jpg)

## What it does

- Checks websites and ports on a schedule, as often as every 20 seconds.
- Can expect a certain status code or word on the page, and retries before calling it down.
- Keeps history with response times, and lists every outage with its length.
- Sends an alert when something goes down and when it is back: Slack, Discord or any JSON webhook.
- Has a public status page at `/status` that never shows addresses or error details. Turn it on in `client.toml`.

It is inspired by Uptime Kuma and written from scratch.

## Know the limits

- Checks run from the one place where this program runs, so a network problem there looks like an outage.
- Editors can check addresses inside your own network. They only see whether a check passed, but give the role only to people you trust.
