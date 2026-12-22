![A book shop as a table with titles and prices](/docs/webtext.jpg)

## What it does

- Reads one page or a whole website and turns it into clean text, without menus, scripts and ads. Headings, lists, tables and links stay (Markdown).
- Finds parts that repeat, like products or events, and makes a table from them. You click what should be a row and which columns you want.
- Gives you all text in one file, one file per page (ZIP), and the table for Excel.
- Reads again every 6 hours, every day or every week if you want.
- Lets you choose which addresses count, like only `/products/`.
- Gives other programs, like a chatbot, the text of any page through one address with a key.
- Follows the rules of each website (robots.txt) and waits a second between two pages.

It is inspired by Firecrawl and Scrapling and written from scratch.

## Your first table

1. Open **Websites**, then **Read a website**, and enter the address.
2. When it has been read, choose **Make a table**.
3. Click the example that looks like one row, then tick the columns.
4. It reads the website again and shows the rows. **Table for Excel** has all of them.

## For programs

An admin makes a key under **For programs**. Then:

```bash
curl -H "authorization: Bearer YOUR-KEY" "http://127.0.0.1:8080/api/read?url=https://example.com"
```

The answer has `url`, `title`, `description` and `text`. People who are signed in can also use:

| Address | What it does |
|---|---|
| `GET`, `POST /api/webtext` | List and create. A new one is read at once |
| `GET`, `PUT`, `DELETE /api/webtext/{id}` | One website and how far it is |
| `POST /api/webtext/{id}/read`, `/stop` | Read again, or stop |
| `GET /api/webtext/{id}/pages` | All pages with text and rows |

## Settings

```toml
[webtext]
allow_private_addresses = false # true lets editors read addresses inside your network
pause_ms = 1000                # between two pages, so websites aren't overloaded
```

## Before you read a website

- Check its terms. Being able to read a page doesn't mean that you may copy or publish it.
- Names, phone numbers and other details about people are protected in many countries, also when they are public.
- The program says who it is (`website-reader`). Websites can shut it out in their robots.txt, and it follows that.

## Know the limits

- It doesn't run JavaScript. Pages that are built in the browser come out empty or incomplete.
- It can't sign in, and it doesn't get around blocks, captchas or limits. This is on purpose.
- Up to 1000 pages per website, 3 MB per page and 1000 rows per page. PDFs and pictures are skipped.
- A page with the same text as an earlier one is left out, and so are table rows that are exactly the same.
- When a website changes its design, a table can lose its columns. Choose them again.
- Whole websites are read slowly: 100 pages take two to five minutes.
