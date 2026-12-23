![A website with its score and what to fix first](/docs/seo.jpg)

# Being found

Checks how well a website can be found, on Google and in the answers of AI assistants. For agencies, and for every business that wants to know what to fix first.

Inspired by [OpenSEO](https://github.com/every-app/open-seo) and [Elmo](https://github.com/elmohq/elmo), and written from scratch.

## What it does

**Website.** It reads a website page by page and makes 25 checks: links that lead nowhere, pages hidden from Google, missing titles, pages not made for phones, slow pages, AI assistants that are shut out, and more. Each problem says why it matters, what to do and where. A score from 0 to 100 shows whether it gets better.

**Search words.** Enter the free export from Google Search Console and see which searches are nearly at the top, and which are seen but not clicked. The next file is compared with the one before.

**AI answers.** Enter what customers would ask, like "Who repairs bicycles in Leeds?", and your competitors. Claude answers with a web search, without being told who asks. You see whether the business is named, who is named instead and which websites are quoted. Answers from ChatGPT and others can be pasted and count too.

**Report.** One link shows a client the score and the list, with your logo. It can be printed or saved as a PDF, and you can end the link at any time.

It repeats checks and questions every day, week or month if you want, and can alert you when a score drops by 5 points or more.

## Settings

In `client.toml`:

```toml
[seo]
allow_private_addresses = false # true lets websites inside your network be checked
pause_ms = 500                 # between two pages of a website
search_web = true              # false for an AI of your own that can't search the web
search_price = 0.01            # US dollars for one web search
most_cost = 5.0                # US dollars for one round of questions, then it stops
```

The AI answers need a key, see `[ai]` in `client.toml`. Everything else works without one.

## For other programs

| Address | What it does |
|---|---|
| `GET /api/seo`, `POST /api/seo` | List or add websites: `{"url", "name", "most_pages", "every_days", "names", "rivals", "questions", "ask_days"}` |
| `GET /api/seo/1` | Settings, state and the last report |
| `PUT /api/seo/1`, `DELETE /api/seo/1` | Change or delete one |
| `POST /api/seo/1/check` | Check it now |
| `POST /api/seo/1/ask`, `GET /api/seo/1/answers` | Ask the AI now, or read the answers |
| `POST /api/seo/1/words` | Send the file from Google as the body |

## Know the limits

- The score is this program's own. Google has no such number, and a high one doesn't promise a high place.
- It doesn't know who links to a website, how often a word is searched in total, or what place a competitor has. Those numbers are sold by other companies.
- It reads pages as they arrive, without running their scripts. Websites that build themselves in the browser look empty here. That is worth knowing, since many AI assistants see them the same way.
- The time of a page is measured from the server, and only until the text has arrived. Pictures and scripts are not counted.
- It follows each website's rules (robots.txt), so pages closed to all robots are not checked. Without being asked, check only websites you may look at.
- An AI answers differently each time, and an answer through its programming door can differ from the app people use. Look at the trend, not at one answer.
- A name is found by its letters. A business called "Apple" is also found in a sentence about fruit, and a misspelled name isn't found.
- The costs shown are worked out from list prices. The bill of the AI company counts.
- 24 checks, 24 files and 2000 answers are kept for each website. Older ones are deleted.
- The checks were tried on real websites. The AI answers were tried with a pretend AI, not yet with a real one, and the file from Google with files made by hand.
