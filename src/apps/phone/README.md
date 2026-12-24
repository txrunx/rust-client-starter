![A caller books a table, and the request is noted for the team](/docs/phone.jpg)

# Phone assistant

Inspired by [Pipecat](https://github.com/pipecat-ai/pipecat), and written from scratch.

## What it does

- Answers calls to a phone number with an AI voice, day and night, several at the same time.
- Tells callers what you wrote down: opening hours, prices, the way to you. If something isn't there, it says so.
- Asks for what you need, like name, day and number of people, and notes it as a request. The team gets an alert and ticks it off.
- Connects callers to a person at the times you set. If nobody answers, it comes back and takes a message.
- Can be interrupted, takes numbers from the phone's keys, and asks if someone is still there when it gets quiet.
- Keeps every call in writing, and gives all requests as a spreadsheet.
- Can be tried in writing, without a phone.

## Set it up

1. Get a key for the Claude API and put it into the environment variable `ANTHROPIC_API_KEY`. Now you can make an assistant under **Phone assistant** and try it in writing.
2. For real calls, get an account and a number at [Twilio](https://www.twilio.com). Accept the AI features in its voice settings. Twilio turns speech into text and text into speech.
3. Put the account's Auth Token into the environment variable `TWILIO_AUTH_TOKEN`.
4. Set `server.site` in `client.toml` to the public address of this server. It must begin with `https://`, and WebSockets must get through.
5. Open the assistant and follow **Connect a phone number**. The address there goes to Twilio, under "A call comes in".

```toml
[phone]
keep_days = 90                 # calls are deleted after so many days, 0 keeps them
most_minutes = 10              # then the assistant says goodbye
most_per_month = 50.0          # US dollars that the AI may cost
```

When the money for the month is used up, or the assistant is paused, calls go to the person. If nobody can be called, callers hear a sentence that you write.

**Alerts** tell you about every new request.

Editors and admins can use it, and see all calls.

## Before you take real calls

- Say in the greeting that an AI answers. In many places this is the law.
- What callers say is kept in writing. Tell them, and follow the rules on recorded calls and personal data where you are.
- Never use it for emergency numbers.

## For programs

Sign in first, like in the starter's guide.

| Address | What it does |
|---|---|
| `GET /api/phone` · `POST /api/phone` | Lists assistants, or makes one from `{"name", "greeting", "about", "asks"}` |
| `PUT /api/phone/{id}` · `DELETE /api/phone/{id}` | Changes or deletes one |
| `GET /api/phone-calls` | All calls with their requests |
| `GET /api/phone-calls/{id}` · `DELETE` | One call, with what was said |
| `POST /api/phone-calls/{id}/done` | `{"done": true}` |
| `POST /api/phone/{id}/practice` | Begins a call in writing |
| `POST /api/phone-calls/{id}/say` | `{"text": "Do you have a table?"}`, gives the call with the answer |

## Know the limits

- It takes calls. It doesn't call people by itself.
- It notes a wish, but it doesn't look into a calendar or book anything. A person confirms it.
- Real phone calls were not tested yet, only the messages that Twilio describes in its documentation. Make a few test calls before you give out the number.
- It works with Twilio only. Twilio, the voice and the AI all charge by use.
- Names and addresses are often misheard. The assistant repeats them, but check them before you rely on them.
- 10 calls at the same time. More go to the person. The same number can call 20 times in one hour.
