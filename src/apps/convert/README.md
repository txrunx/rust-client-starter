![A folder of invoices as a list, with one value marked to check](/docs/convert.jpg)

# Documents to text, tables and lists

Inspired by Docling, and written from scratch.

People add PDFs, scans, photos and Office files. Each one becomes clean text with its headings, lists and tables. From a whole folder, the AI makes one list, like number, date and total of every invoice.

## What it does

- Reads PDF, Word, PowerPoint, Excel, OpenDocument tables, CSV, web pages, text and Markdown, and photos of paper as JPG and PNG.
- Finds headings, paragraphs, lists and tables in a PDF from where the words stand. Two columns are read one after the other.
- Leaves out page numbers and the lines that nearly every page repeats. A table that goes on over the page becomes one table.
- Reads scans on this computer. Nothing is sent to anyone for this. An admin switches it on at "Reading scans", which downloads 12 MB once.
- Gives the text as Markdown, each table for Excel, or a whole folder as one zip.
- Fills in a list. You say what to look for, one column per line, and the AI finds it in every document, with its page.
- Marks a value with "Check" when it isn't in the document like this. People correct it and save.
- Folders are private or shared with everyone who has an account.
- Other programs can send a file and get text and tables back. The key is made at "For programs".

## Set it up

Reading documents works without an AI. For the lists, put the key of the AI into `ANTHROPIC_API_KEY`. The text of the documents is then sent to the AI service.

```toml
[convert]
keep_days = 0            # documents are deleted after so many days, 0 keeps them
most_per_month = 50.0    # US dollars that the AI may cost for filling in lists
```

## For programs

```sh
curl -H "authorization: Bearer YOUR-KEY" --data-binary @report.pdf "https://docs.example.com/api/convert?file=report.pdf"
```

The answer has `pages`, `unread_pages`, `markdown` and `parts`. Each part has its `page` and its `kind`: `heading`, `text`, `list` or `table`. The file is not kept.

With an account: `GET` and `POST /api/folders`, `GET /api/folders/{id}`, `POST /api/folders/{id}?file=name.pdf`, `GET /api/folders/{id}/{document}`.

## Know the limits

- Tables are found by the gaps between their columns, not by drawn lines. Tables with cells that span several columns can come out wrong.
- Bold headings are found only when the PDF carries its fonts in a usual form. Footnotes, formulas and pictures are not marked. Pictures inside a page with text are not read.
- In scans, a single letter or digit that stands alone is often missed, so a cell can stay empty. Letters with accents often lose them, and handwriting mostly doesn't work. Compare numbers from scans with the paper.
- "Check" only says that a value isn't in the document. A value without it can still be the wrong one, like the sum without tax.
- Old Office files (.doc, .ppt) must be saved in a new format first. PDFs with a password must be saved without it.
- One file is read at a time. All files sent at once can have 60 MB, and a PDF 1000 pages, of which 200 can be scans.
