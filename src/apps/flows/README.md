![An automation that puts orders into a table and reports the big ones](/docs/flows.jpg)

## What it does

- Runs steps by themselves when something happens: another program sends data, a time has come, a news feed has something new, or you press the button.
- Shows each automation as a picture from top to bottom. Click a card to change it, or a plus to add a step there.
- Has ten kinds of steps: chat message (Slack or Discord), email, calling a web address, adding a row to a table, looking in a table, checking something with a yes and a no way, repeating for each entry of a list, waiting, preparing values, and stopping.
- Lists the values you can use next to each form, with what they were last time.
- Keeps what happened in simple tables, with a file for Excel.
- Shows every run step by step: what went in, what came out, and what went wrong. A run can be started again with the same data.
- Waits for minutes or weeks, also when the program is restarted in between.
- Tries again by itself when another program is busy or can't be reached.
- Hides your keys and webhook addresses in the history.

It is inspired by Activepieces and written from scratch.

## Your first automation

1. Open **Automations**, then **New automation**, and pick a ready-made one.
2. Click the first card to choose the start. For orders or forms, take "Another program sends data" and copy the web address from the picture.
3. Send something to that address once, while the automation is still off. It only keeps the data as an example, so you see real values while you build.
4. Add steps with the plus signs. Copy names like `{{trigger.body.name}}` into the fields.
5. Press **Run now** to try it, look at the run, then **Switch on**.

To try the web address yourself:

```bash
curl -H "content-type: application/json" -d '{"number": 1, "customer": {"name": "Ann"}, "total": 900}' https://your-site.example/hook/YOUR-ADDRESS
```

## Values

| You write | You get |
|---|---|
| `{{trigger.body.customer.name}}` | Something that was sent |
| `{{trigger.body.items.0.name}}` | The first entry of a list |
| `{{step3.body.price}}` | What step 3 gave |
| `{{item.name}}`, `{{number}}` | The current entry inside "Repeat for each" |
| `{{secret.shop}}` | A saved secret |
| `{{today}}`, `{{now}}` | The date, or date and time |

Add `upper`, `lower`, `trim`, `first`, `last` or `count` after a `|` to change a value, like `{{trigger.body.name | first}}`. A name that leads to nothing becomes empty, and the run says so.

## Settings

```toml
[flows]
allow_private_addresses = false # true lets editors call addresses inside your network
keep_days = 30                 # the history of finished runs is deleted after this
```

Emails need the `[mail]` section. Set `site` under `[server]`, so the web addresses are shown the way others reach them.

## API

| Address | What it does |
|---|---|
| `POST /hook/{address}` | Starts an automation. JSON, a form or plain text, up to 256 KB |
| `GET`, `POST /api/flows` | List and create |
| `GET`, `PUT`, `DELETE /api/flows/{id}` | One automation with its steps |
| `POST /api/flows/{id}/run` | Run it now |
| `GET /api/flows/{id}/runs`, `GET /api/runs/{id}` | The history, and one run with its steps |
| `PUT`, `DELETE /api/flow-secrets/{name}` | Save or delete a secret |
| `GET /api/flow-tables/{id}` | The newest 1000 rows of a table |

## Know the limits

- There are no ready-made connections to hundreds of services like in the original. Anything with a web address (API) can be called with the step "Call a web address", but you need its description and a key.
- Services that need signing in with a window, like Google Sheets or Gmail, can't be connected directly.
- Whoever knows the web address of an automation can start it. Treat it like a password.
- A web page of another site can't send a form directly from the visitor's browser to the address. Its server has to do that.
- 8 runs work at the same time, and 1000 can wait in line. After that, the address answers 429.
- A list can have 500 entries, and a run 2000 steps.
- If the program stops in the middle of a step, that run is marked as failed, because the step may have done its work. Look, then press **Run it again** if it's needed.
- A feed is read for the first time without starting anything. At most 20 new items start a run each time.
- Editors can use all secrets, and could send them somewhere. Only make people editors that you trust.
