![A short link with its QR code and clicks per day](/docs/links.jpg)

## What it does

- Makes short links with a name you choose, like `go.example.com/go/menu`, or a random one.
- Makes a QR code for each link: PNG for screens, SVG for print.
- Can send people to a new address later, so printed codes keep working.
- Counts clicks per day, QR scans, devices and the websites people came from.
- Can pause a link or end it on a certain day.
- Exports the list as a spreadsheet.

It is inspired by Dub and written from scratch. Set `site` under `[server]` in `client.toml` to the public address **before** printing a QR code, because the address is part of the code.

## Know the limits

- It counts clicks, not people, and it doesn't show countries. Only daily totals are stored, never who clicked.
- Printed codes stop working if this program is offline or the domain expires.
- Clicks are saved every 3 seconds, so a power cut can lose the last few.
- All short links on one installation share one address.
