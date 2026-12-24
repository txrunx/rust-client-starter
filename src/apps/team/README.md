![The AI team](/docs/team.jpg)

# AI team

Inspired by OpenMausBot, and written from scratch.

## What it does

A small team of AI helpers that you chat with. Each one has its own job, notes, files, routines and permissions.

- **Ready-made helpers**: a researcher, a writer, a mail helper and a watcher. Change them, or begin with an empty page.
- **Tools you switch on for each helper**: search the web, read web pages and PDFs, send emails. Without them it only has its notes and files.
- **It asks first.** You see every email in full and say yes or no. Your own addresses can be free of this, for example for a daily summary.
- **Chats with several helpers**: they read the same chat and hand work over to each other, up to 6 times before you write again.
- **Files**: give it price lists, templates or reports. It writes its results as files too, and asks before it replaces one of yours.
- **Notes**: it keeps in mind what you want for the next time. You can read, change and delete every note.
- **Routines**: "Every working day at 08:00, read these three pages and tell me what is new".
- **Every step is shown**, also while it works, and you can stop it.

## Set it up

1. Get a key for the Claude API and put it into the environment variable `ANTHROPIC_API_KEY`.
2. For emails, fill in `[mail]` in `client.toml`.
3. Open **AI team**, choose a ready-made helper and give it a small task.

```toml
[team]
allow_private_addresses = false # true lets helpers read pages inside your network
keep_days = 0                  # chats are deleted after so many days, 0 keeps them
most_per_answer = 2.0          # US dollars that the AI may cost for one answer
most_per_month = 50.0          # and for all helpers together
```

Editors and admins can use it. A helper belongs to the person who made it, unless "Everyone in the team may use it" is on. Then everybody sees its notes and files, but only the owner and admins can change it. Chats and routines are always private to one person.

**Alerts** can tell you when a helper needs an answer and when a routine is done.

## How it stays safe

- What stands on a web page or in a file is never an order for the helper.
- A page could still try to make a helper carry something out in a web address. So it only opens addresses that it was given or really found: from you, from a search, or as a link on a page. For every other one it asks you.
- Links in answers can only be clicked if the helper really saw the address.
- A question that nobody answers within a day counts as a no, and the answer ends.
- Routines of people who have left, or may no longer edit, are not done any more.

## For programs

Sign in first, then use the same cookie.

| Address | What it does |
|---|---|
| `GET` / `POST /api/team` | List helpers, or make one: `{"name": "Nora", "role": "Finds things out", "job": "…", "searches": true, "reads_web": true, "mails": false, "shared": false}` |
| `GET` / `PUT` / `DELETE /api/team/{id}` | One helper with its files and routines |
| `POST /api/team/{id}/files` | Give it a text: `{"name": "Prices.md", "text": "…"}` |
| `GET /api/team/{id}/files/{file}` | Read a file |
| `POST /api/team/{id}/routines` | `{"name": "Morning", "task": "…", "time": "08:00", "days": [true, true, true, true, true, false, false]}`, Monday first |
| `DELETE /api/team-routines/{id}` | Delete a routine |
| `GET` / `POST /api/team-chats` | List chats, or begin one: `{"members": [1], "text": "…"}` |
| `GET` / `DELETE /api/team-chats/{id}` | One chat with its messages. `is_working` says if it is still busy, and `asks` what it wants to know |
| `POST /api/team-chats/{id}/messages` | `{"text": "…", "to": 1}` |
| `POST /api/team-chats/{id}/answer` | `{"question": 3, "yes": true}`, with the number from `asks` |
| `POST /api/team-chats/{id}/stop` | Stop the answer |

## Know the limits

- It has no computer of its own: it can't click through websites, run programs or sign in anywhere. For tasks in a browser there is the [browser helper](https://github.com/txrunx/rust-browser-helper).
- Searching the web only works with Claude. It costs about one cent for each search, on top of the text.
- Files are text only: Word, PDF, Excel and web pages are turned into text when you add them, and scans without text can't be read here. Its own files are texts like Markdown and CSV.
- It can make mistakes and leave things out. Check the pages behind important facts.
- What you write, the notes, and the files and pages that it reads go to the AI service.
- If the program stops during an answer, the answer is lost and says so. An email that you already allowed may have been sent.
