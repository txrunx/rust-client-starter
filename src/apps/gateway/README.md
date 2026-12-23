![The list of services in the gateway, with calls and costs of this month and the address for programs](/docs/gateway.jpg)

# One key for many services

Companies pay for more and more online services: AI, maps, weather, company data, messages. Each has its own secret key, and copies of these keys end up in every program. This gateway keeps the secrets in one place. Your programs, clients and AI assistants get a key from you instead, with the limits you set.

Inspired by [Treg](https://github.com/superdesigndev/treg), written fresh in Rust.

## What it does

- Passes requests on to any service with a web address, and adds its secret on the way. Whoever has a key never sees the secret.
- Gives every program, person or client a key of its own, for the services you choose.
- Limits each key: calls per minute, calls per day, cost per month. A key that has used up its money stops, and the usual alerts tell you.
- Adds up the cost for every key and service, and makes a table for Excel. Handy for passing costs on to clients.
- Uses the same answer again for as long as you say, so repeated questions cost nothing.
- Lets a service be read only, or opens only some of its paths.
- Works as an MCP server, so AI assistants find every service as a tool.
- Lists every call with time, answer and cost, but not what was asked or answered.
- Lets you try a service on its page.

## Start

```
cargo run
```

1. **New service**: the address and the secret from the service's own guide, and what one call costs.
2. **New key**: a name and the services it may use. Copy the key, it's shown once.
3. In the program, replace the address of the service with the one from the list:

```
curl -H "authorization: Bearer YOUR-KEY" "http://localhost:8080/use/weather/forecast?latitude=52.5&longitude=13.4"
```

Most ready-made libraries let you set the address and the key, so they work without changes. The key can also come in the header `x-api-key`.

For an AI assistant enter the address `http://localhost:8080/mcp` and the same key as a bearer token. Write under "What it's good for" what the service does and which paths it has. The assistant reads that and nothing else.

## Answers from the gateway itself

| Number | What it means |
|---|---|
| 401 | The key is missing, wrong or switched off |
| 402 | The key has used up its money for this month |
| 403 | This path isn't allowed |
| 404 | This key has no service with that name |
| 405 | The service can only be read |
| 429 | Too many calls in this minute or on this day |
| 502 | The service didn't answer |

Everything else comes from the service. The header `x-gateway-cache` says `hit` if an answer was used again.

## Settings

In `client.toml`:

```toml
[gateway]
allow_private_addresses = false # true lets services be inside your network
keep_days = 30                 # the list of calls is deleted after this, the totals stay longer
currency = "$"
```

## For programs

| Request | What it does |
|---|---|
| `GET /use` | The services this key can use |
| any `/use/weather/...` | Passes the request on |
| `POST /mcp` | For AI assistants (Model Context Protocol) |
| `GET /api/gateway`, `POST /api/gateway` | List or add services: `{"secret": "...", "settings": {"name", "word", "url", "login", ...}}` |
| `PUT /api/gateway/1`, `DELETE /api/gateway/1` | Change or delete one |
| `GET /api/gateway-keys`, `POST /api/gateway-keys` | List or make keys |
| `PUT /api/gateway-keys/1`, `DELETE /api/gateway-keys/1` | Change or delete one |
| `GET /api/gateway-usage` | What was used this month |

The addresses with `/api` need a signed-in user, the others need a key.

## Know the limits

- The secrets of the services are saved as they are in the database file. No page shows them, but whoever can copy that file has them. Protect the server and its backups.
- Put it behind HTTPS before keys travel over the internet. The [main guide](/README.md) says how.
- The costs come from the one price per call that you enter. A service that charges by the word, like most AI, costs a different amount each time, so there the total is only a rough guide. Set a limit at the service too.
- A call whose answer has a number from 400 up counts as free here. Some services charge for those too.
- An answer is passed on when it's complete. Answers that arrive word by word come all at once, and two minutes is the longest wait. WebSockets don't work.
- Requests can have 10 MB and answers 25 MB.
- With "Use answers again" on, every key gets the same answer to the same question. Leave it at 0 where answers must be fresh.
- If a service repeats its secret in an answer, the gateway hides it, but not when it's changed or cut into pieces.
- Refused calls aren't in the list.
- Check that each service allows you to pass its results on to others. Many don't.
- It was tried with three real public services without an account. The AI door was tried with requests written by hand, not yet with an AI assistant.
