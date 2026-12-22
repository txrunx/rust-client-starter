![A price change found by the tracker](/docs/changes.jpg)

## What it does

- Reads web pages on a schedule and saves a version whenever the text changes.
- Shows what was added and removed, line by line.
- Can watch only one part of a page and ignore noisy lines, like dates and counters.
- Sends an alert on every change, or only when certain words appear: Slack, Discord or any JSON webhook.

It is inspired by changedetection.io and written from scratch.

## Know the limits

- It reads the page as the server sends it. Pages that JavaScript builds in the browser, or that need a sign-in, can't be tracked yet.
- It refuses addresses inside your own network unless you set `allow_private_addresses = true` in `client.toml`.
- Check a website's terms before tracking it for a client.
