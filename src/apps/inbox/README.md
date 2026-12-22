![A conversation with a visitor](/docs/inbox.jpg)

## What it does

- Gives your website a chat. Use a link or button, or show the chat inside a page.
- Collects all messages in one inbox. The whole team sees who is waiting, for how long, and who answers.
- Keeps texts you use often, like opening hours. One click puts them into your answer.
- Has notes that only your team sees, and shows earlier conversations with the same person.
- Emails your answer to visitors who left the page, if they gave an address.
- Tells your team in Slack, Discord or any JSON webhook when someone writes.
- Shows how long people usually wait for the first answer.

It is inspired by Chatwoot and written from scratch.

To send emails, fill in `[mail]` and set `site` under `[server]` in `client.toml`. The password goes into the environment variable `MAIL_PASSWORD`. To show the chat inside a website, add that website to `websites` under `[server]` and start the program again.

## Know the limits

- It doesn't receive emails, and it isn't connected to WhatsApp, Instagram or Facebook. People write on the chat page only.
- New messages show up after up to five seconds. There is no "is typing" sign.
- Visitors can't send pictures or files.
- There is no bot. If nobody answers, nobody answers, so write your hours in the greeting.
- A visitor finds the conversation again only with its own address or the link in the email. Inside a website, leaving the page starts a new one.
- The inbox doesn't ring. Use the alerts to hear about new messages.
- Conversations stay until you delete them. You collect names and email addresses, so the usual privacy rules apply to you.
