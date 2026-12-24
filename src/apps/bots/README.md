![A visitor asks about prices and opening hours, and the answers name their sources](/docs/bots.jpg)

# Assistants

Inspired by [Dify](https://github.com/langgenius/dify), and written from scratch.

## What it does

- Answers questions from your own documents, and shows where each answer comes from.
- Reads PDF, Word, PowerPoint, Excel, web pages, text files and whole websites. Websites are read again every week.
- Collects the questions that the documents don't answer. You write the answer once, and the assistant knows it from then on.
- Looks things up in your other systems, like the state of an order.
- Takes messages for the team, with a name and a way to answer, and sends an alert.
- Works by link, inside your website, only for your team, or for another program.
- Stops at a number of questions per day and at a cost per month that you set.

You can have several assistants. Each one only knows its own documents.

## Your first assistant

You need a key for the AI in `ANTHROPIC_API_KEY`. The model and prices are under `[ai]` in `client.toml`.

1. Open **Assistants**, then **New assistant**, and give it a name.
2. Add your price list, your rules or your website.
3. Ask it something under **Ask it**. Open the sources below the answer and check them.
4. Turn on **Everyone with the link can ask** in its settings. The link is under **Link and website**.
5. Look at **Not answered** once a week.

To show it inside your website, add the website to `websites` under `[server]` in `client.toml`. The page then shows the code to paste.

## Connect another system

An admin can add tools. A tool is an address that the assistant may ask:

| Field | Example |
|---|---|
| Name | `order_status` |
| What it does | Gives the state of an order. Use it when someone asks where their order is |
| Address | `https://shop.example/api/orders/{number}` |
| What it needs | `number: The order number, like A-1001` |
| Header and secret | `Authorization` and `Bearer …` |

The AI never sees the secret, and visitors can't change which server is asked. But everyone who can ask the assistant can make it use its tools. An order number alone doesn't prove who someone is, so don't return addresses or payment details, and don't let a public assistant cancel or change things.

## For programs

An admin makes a key under **Link and website**. The answer comes back with its sources:

```bash
curl -H "authorization: Bearer YOUR-KEY" -H "content-type: application/json" \
  -d '{"question": "When are you open?"}' https://your-site.example/api/ask
```

Send the `conversation` from the answer along to ask further.

| Address | What it does |
|---|---|
| `POST /api/ask` | Ask, with the key of an assistant |
| `GET`, `POST /api/bots` | List and create |
| `GET`, `PUT`, `DELETE /api/bots/{id}` | One assistant with its documents and open questions |
| `POST /api/bots/{id}/texts` | Add a text |
| `DELETE /api/bots/{id}/documents/{document}` | Remove a document |

## Settings

```toml
[bots]
allow_private_addresses = false # true lets websites and tools inside your network be used
keep_days = 90                 # conversations are deleted so long after the last question
```

## Know the limits

- The AI can be wrong, even with a source below the answer. Visitors are told so. Don't use it alone for medical, legal or safety questions.
- Questions and the passages that fit them are sent to the AI service. Say so in your privacy notice, and don't add documents that visitors mustn't see: everything it knows can end up in an answer.
- If the AI's safety checks refuse a question, another Claude model is asked instead. This is on from the start.
- Passages are found by their words, not by their meaning. The AI searches again with other words, but a document in another language than the question is found less often.
- One assistant knows up to 6000 passages, which is about 3000 pages.
- Scans have no words to read. Turn them into text first. Pictures in documents are ignored too.
- Pages that are built with JavaScript can't be read, and robots.txt is followed.
- The answer appears when it is complete, after some seconds, not word by word.
- The cost limit is checked before each answer, so the last one can go a little over it.
