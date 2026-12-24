![A note that the AI wrote from a handbook, with a table of temperatures and its sources](/docs/study.jpg)

# Notebooks

Inspired by [Open Notebook](https://github.com/lfnovo/open-notebook) and [DeepTutor](https://github.com/HKUDS/DeepTutor), and written from scratch.

## What it does

- Collects documents about one thing in a notebook: PDF, Word, PowerPoint, Excel, web pages, text files and whole websites.
- Answers questions from them, and shows where each answer comes from.
- Teaches, if you want: it leads you to the answer with hints and questions.
- Writes from the documents: a summary, a study guide, questions and answers, a comparison, a timeline, the preparation for a meeting, or what you describe.
- Makes cards to practise, with wrong answers to choose from and the reason for the right one.
- Brings each card back when it is time to remember it: after 1 day, 3 days, a week and so on.
- Shows the person who made a shared notebook how far everyone is.

A notebook is only yours until you share it. In a shared one everyone with an account can ask and practise, and editors can change it. Questions stay private: nobody else sees what you asked.

## Your first notebook

You need a key for the AI in `ANTHROPIC_API_KEY`. The model and prices are under `[ai]` in `client.toml`.

1. Open **Notebooks**, then **New notebook**. Say what it is for, because the AI follows it.
2. Add your files under **Documents**.
3. Ask something under **Ask**. Open the sources below the answer and check them.
4. Let it write a summary under **Notes**. You can edit, download or add it to the documents.
5. Let it make cards under **Cards**, read them once, and correct what is wrong.
6. Practise a few minutes every day. Up to 20 new cards are added per day.

**Download** under **Cards** gives a table with question, answer and reason. Other programs for learning cards, like Anki, can read it.

## For programs

| Address | What it does |
|---|---|
| `GET`, `POST /api/study` | List and create |
| `GET`, `DELETE /api/study/{id}` | One notebook with its documents, notes and cards |
| `POST /api/study/{id}/texts` | Add a text with `name` and `text` |
| `POST /api/study/{id}/ask` | Ask with `question`. Send `thread` from the answer along to ask further, and `tutor: true` for a lesson |

## Settings

```toml
[study]
allow_private_addresses = false # true lets websites inside your network be read
most_per_day = 100             # questions, notes and sets of cards for each person
most_per_month = 50.0          # US dollars that the AI may cost for all notebooks together
```

## Know the limits

- The AI can be wrong, even with a source below the answer. Someone who knows the subject should read the cards before others learn from them.
- The progress is for learning. It isn't an exam or a certificate: people mark themselves how well they knew a card.
- Questions and the documents they need are sent to the AI service. Check that you may do that with your documents.
- If the AI's safety checks refuse a question, another Claude model is asked instead. This is on from the start.
- A note or a set of cards reads the chosen documents completely, up to about 200 pages at once. Choose fewer documents if there are more.
- For questions, passages are found by their words, not by their meaning. The AI searches again with other words.
- Scans have no words to read. Turn them into text first. Pictures in documents are ignored too.
- Pages that are built with JavaScript can't be read, and robots.txt is followed.
- There are no spoken summaries.
- The cost limit is checked before each answer, so the last ones can go a little over it.
