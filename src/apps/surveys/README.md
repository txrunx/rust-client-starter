![Survey results with bars](/docs/surveys.jpg)

## What it does

- Asks five kinds of questions: rating, "would you recommend us", choose one, choose any, and written answers.
- Gives each survey its own link. People answer on a phone or computer without signing in.
- Shows the average, the recommendation score, a bar for each choice, and what people wrote.
- Keeps the questions fixed once people have answered, so results stay comparable. Copy a survey to change it.
- Lets you read or delete single answers, and exports everything as a spreadsheet.

It is inspired by Formbricks and written from scratch.

Set `site` under `[server]` in `client.toml` to the public address, so the link you copy is the right one.

## Know the limits

- The same person can answer more than once. Don't use it for votes that matter.
- It doesn't pop up inside a website or app. Share the link, or put it behind a QR code.
- Every question is shown to everyone. There are no questions that depend on earlier answers.
- It doesn't send a message when an answer comes in.
- A survey holds up to 20,000 answers.
- If you ask for names or health details, the usual privacy rules apply to you.
