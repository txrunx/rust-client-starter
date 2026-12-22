![A lease that two people signed](/docs/signing.jpg)

## What it does

- Takes a PDF, and gives each person who signs a link of their own. They sign on a phone or computer without an account.
- Sends the links by email, all at once or one after the other. Without a mail server you pass the links on yourself.
- Shows who opened the document, who signed and who declined, with the reason.
- Adds a page with all signatures, names, times and the file's fingerprint. The uploaded file stays inside the signed PDF unchanged.
- Emails everyone their copy at the end, and tells your team in Slack, Discord or any JSON webhook.
- Copies a document, so the same form can go to the next person.

It is inspired by Documenso and written from scratch.

To send emails, fill in `[mail]` and set `site` under `[server]` in `client.toml`. The password goes into the environment variable `MAIL_PASSWORD`.

## Know the limits

- **Ask a lawyer before you rely on it.** This is a simple electronic signature: a typed name and a tick. Many everyday agreements accept that, but some papers need more, such as property sales, wills or anything that asks for a qualified signature. The rules differ by country.
- The signatures are on an extra page at the end, not on the dotted line inside the document.
- Signers can't fill in fields. Complete the PDF before you upload it.
- It proves that someone used the link that was sent to an email address. It doesn't check passports or phone numbers, and it doesn't record IP addresses.
- Without email, your own team sees the links. The signature page then says that you passed the link on.
- The signed PDF has no certificate, so a PDF reader doesn't show a "valid signature" mark. The fingerprint shows whether the uploaded file was changed.
- Names and titles can use Western European letters only.
- Up to 20 MB and 10 people for each document. PDFs with a password are refused.
- It doesn't send reminders by itself. You can send the email again with one click.
