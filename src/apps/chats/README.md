![A chat that asks for a quote](/docs/chats.jpg)

## What it does

- Asks one question at a time, like a chat. People answer on a phone or computer without signing in.
- Takes written answers, buttons, email addresses, phone numbers, numbers and dates, and asks again when something looks wrong.
- Skips questions that don't matter: each button can lead to its own step, or to the end.
- Uses earlier answers in later texts, like "Thanks, {Name}".
- Keeps every answer as soon as it is given, so you also see people who stopped halfway, and at which question.
- Sends each finished chat to Slack, Discord or any JSON webhook, and exports everything as a spreadsheet.
- Can be shown inside your own website.

It is inspired by Typebot and written from scratch.

Set `site` under `[server]` in `client.toml` to the public address, so the link you copy is the right one.

To show a chat inside a website, add that website to `websites` under `[server]`, start the program again, and paste the code from the chat's page. The website needs `https`, and so does this program.

## Know the limits

- It follows the steps you write. It has no AI and can't answer questions.
- One person can chat more than once.
- After the last question, answers can't be changed any more, because they were already sent on.
- Each answer loads the page again. That is quick, but there is no typing animation.
- It doesn't take files or payments, and it doesn't book times in a calendar.
- Unfinished chats are deleted after 30 days. A chat form holds up to 20,000 chats.
- You collect names and phone numbers, so tell people what you use them for. The usual privacy rules apply to you.
