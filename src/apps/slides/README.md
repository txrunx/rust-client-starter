![A presentation in the design of a company, ready for PowerPoint](/docs/slides.jpg)

# Presentations from a text

Inspired by Presenton, and written from scratch.

Someone writes a few words, or adds a report. The AI makes slides from it, in the design of the company. They are finished as a PowerPoint file in which every text can be changed, and as a PDF.

## What it does

- Makes 5 to 20 slides from what you want, a text, or a document: PDF, Word, PowerPoint, Excel, web page or text.
- Works without an AI too. Your own text becomes slides as it is. A line that begins with `#` starts a new slide.
- Has seven kinds of slides: title, points, two sides, table, bars, large numbers and quote.
- Puts your colour, your logo and your line at the bottom on every slide. An admin sets them once, at "Slide design".
- Chooses the size of the letters so that everything fits, and says so when a slide is too full.
- Marks numbers that the AI wrote and that aren't in your text. A quote is marked when its words were changed. Without a text to compare, the page says that everything must be checked.
- Writes notes for the speaker. They are in the PowerPoint file, and nobody with a link sees them.
- Lets people change, move, add and delete slides, or tell the AI what to change on one of them.
- Shows the slides in the browser. Enter goes on to the next one.
- Shares a presentation with people who have no account, by a secret link that can be stopped.

## Set it up

Your own text works without an AI. For the rest, put the key of the AI into `ANTHROPIC_API_KEY`. The text and the documents are then sent to the AI service.

```toml
[slides]
most_per_month = 50.0    # US dollars that the AI may cost for writing slides
```

## For programs

With an account:

- `GET /api/slides` gives all presentations, and `GET /api/slides/{id}` one of them.
- `POST /api/slides` makes one. `{"name": "Our year", "text": "# Orders\nMore orders"}` uses the text as it is. With `"write": {"count": 8, "wish": "For the sales team"}` the AI writes. It is ready when `is_writing` is false.
- `PUT /api/slides/{id}` replaces the slides, and `DELETE` deletes the presentation.
- `/slides/{id}/file.pptx` and `/slides/{id}/file.pdf` give the files.

## Know the limits

- There is one design for all presentations, with seven kinds of slides. An existing PowerPoint template can't be used.
- No pictures are made or added, only the logo. The bars in PowerPoint are plain shapes, not a chart with a data sheet.
- The check on numbers only says that a number isn't in your text. A number without a mark can still stand in the wrong place. Single digits aren't checked, and words aren't either.
- The PDF can show Western European letters only. For other languages, save the PowerPoint file as PDF.
- Letters are measured as Arial. In other scripts, like Chinese or Arabic, lines can break in the wrong place, and right-to-left writing isn't supported.
- Scans can't be read here. PDFs with columns can come out in the wrong order.
- The money limit is checked before each answer, so the last one can go a little over it.
