![A newsletter with its preview](/docs/news.jpg)

## What it does

- Keeps subscribers on lists, with a note of how each person agreed.
- Has a public sign-up page at `/news/join`. People confirm by email before they get anything.
- Writes newsletters in simple text with headings, links, pictures and buttons, and shows a preview.
- Sends through your own mail server, at the speed you set. You can stop and go on.
- Puts an unsubscribe link in every email, and supports the unsubscribe button of mail programs.
- Shows which addresses were refused, and why.

It is inspired by Listmonk and written from scratch.

## Before you send

1. Set `site` under `[server]`, `address` under `[news]` and everything under `[mail]` in `client.toml`.
2. Put the mail password in the environment variable `MAIL_PASSWORD`, never in the file.
3. Ask your mail provider how to set SPF, DKIM and DMARC for your domain. Without them, most newsletters end up in spam.
4. Use HTTPS. Mail programs only show their unsubscribe button for `https://` addresses.
5. Send yourself a test.

## Know the limits

- It doesn't count opens or clicks.
- It only sees addresses that the mail server refuses at once. Emails that bounce later go to the inbox of the sender address.
- You can't upload pictures. They need an `https://` address, such as one on your website.
- One newsletter goes to everyone on the chosen lists. There are no automatic series.
- If the program is stopped in the middle of one email, that person is marked "unclear" and not tried again, so nobody gets it twice.
