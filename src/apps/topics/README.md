![A topic with a weekly summary and the newest posts](/docs/topics.jpg)

# Topics

Inspired by [Agent Reach](https://github.com/Panniantong/Agent-Reach), and written from scratch.

## What it does

- Collects what people say and ask about a topic, like "bike repair", every few hours, every day or every week.
- Looks on Bluesky, Mastodon, Lemmy, Stack Exchange, Hacker News, GitHub, YouTube and in any news, blog or podcast feed.
- Lets you keep the good posts, hide the rest, show only questions, and take everything to Excel.
- Lets an AI write each week what people talk about and ask. Every point has links to the posts it comes from.
- Gives a client a page with the summary and the posts you kept, by link, without an account.
- Sends an alert when there is something new.
- Gives AI assistants a door: they can search these places, read a page or a discussion with its answers, and use your topics.

## Your first topic

1. Open **Topics**, then **New topic**, and enter 2 or 3 words, like `bike repair`. Each line is a search of its own.
2. Choose the places. For Stack Exchange, name the sites that fit, like `bicycles diy`.
3. After a minute the posts are there. Press **Keep** on those worth answering.
4. If posts about something else come in, add a word from them under **Words to leave out**.

**Search now** looks once, without a topic, and reads single addresses as clean text.

## Connect an AI assistant

An admin makes a key under **Let AI assistants search and read**. The page shows the line for Claude Code. Other assistants need the address `/topics/mcp` of your site and the header `Authorization: Bearer YOUR-KEY`.

| Tool | What it does |
|---|---|
| `search_places` | Searches several places for new posts |
| `read_page` | Reads a page. Discussions on Hacker News, Stack Exchange, GitHub and Bluesky come with their answers |
| `list_topics` | Lists your topics |
| `topic_posts` | Gives the posts of a topic, or only the questions |

It can only search and read. But posts are written by strangers, and some try to give orders to an AI. Don't let an assistant that reads them send or delete things without asking you.

## Keys

Most places need no key. These are read from the environment:

| Name | For |
|---|---|
| `ANTHROPIC_API_KEY` | The weekly summary. The model and prices are under `[ai]` |
| `YOUTUBE_KEY` | Searching YouTube. Google gives this key for free |

If the AI's safety checks refuse a summary, another Claude model is asked instead. This is on from the start.

## Settings

```toml
[topics]
allow_private_addresses = false # true lets feeds and pages inside your network be read
mastodon = "https://mastodon.social" # the servers of these networks that are searched
lemmy = "https://lemmy.world"
```

## For programs

| Address | What it does |
|---|---|
| `GET`, `POST /api/topics` | List and create. A new one is searched at once |
| `GET`, `PUT`, `DELETE /api/topics/{id}` | One topic with its posts and summary |
| `POST /api/topics/{id}/look`, `/sum` | Look now, or write the summary now |

## Know the limits

- Reddit, X, Facebook, Instagram, TikTok and LinkedIn are not there. They need a contract or a borrowed login, and a borrowed login can get your account closed.
- Mastodon is only searched for hashtags, on one server: `bike repair` finds #bikerepair.
- Posts are only collected from the last 30 days. Older ones are removed unless you keep them.
- All words of a line must stand near each other in a post. Stack Exchange searches in its own way.
- Each place gives up to 50 posts per search. A very common word misses some.
- Places are asked slowly because they have limits. When one asks for a break, it is named on the page and the next round tries again.
- Posts by programs are skipped on GitHub, but not everywhere.
- The AI can misunderstand a post. Open the link before you act on it.
- Pages that are built in the browser with JavaScript come out empty, and robots.txt is followed.
- Posts belong to the people who wrote them. Link to them, and don't publish lists of people.
