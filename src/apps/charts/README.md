![A board with totals, a line over the year and bars for each shop](/docs/charts.jpg)

## What it does

- Reads Excel, OpenDocument and CSV files, and Google Sheets that are open by link.
- Reads links again by itself, every hour, day or week, so the charts stay up to date.
- Finds the names of the columns, dates and numbers, also when there are titles above the table or commas instead of points.
- Makes a first board for you. Then you change it or add charts, without formulas.
- Shows bars, stacked bars, lines, single large numbers and tables.
- Counts, totals, averages, lowest, highest and how many different values, with filters.
- Shows the last 30 days, this year or any days you choose, and compares numbers with the days before.
- Marks a month that isn't over yet, so it doesn't look like a drop.
- Shares a board by a secret link, for a client or a screen on the wall. You can stop the link at any time.
- Gives each chart's numbers as a file for Excel, and prints boards without the menu.

It is inspired by Metabase and written from scratch.

## Your first board

1. Open **Charts**, then **Add data**. Choose a file, or paste the link of a Google sheet.
2. Check how each column is understood. Give amounts a unit like `$`, because Excel files don't say it.
3. Choose **Make a board**.

A good table has one name above each column and one row for each sale, visit or booking. Lines with totals at the end are left out by themselves.

## Newer numbers

- **From a link:** nothing to do. If a link stops working, the old numbers stay and the board tells you why.
- **From a file:** open the data and choose **Replace**. The charts stay the same, as long as the columns keep their names.
- **From another program:** send the file to `PUT /api/data/{id}/file`, signed in as an editor.

For a Google sheet, choose **Share**, then **Anyone with the link**. Everyone who has that link can then read the sheet, so don't do this with private data.

## Know the limits

- It reads tables, not databases. It doesn't connect to MySQL or PostgreSQL.
- At most 20 MB, 200,000 rows and 200 columns for each table.
- One chart uses one table. It can't combine two.
- Excel files with a password can't be opened, and pivot tables and Excel's own charts aren't taken over.
- Formulas show the result that was saved in the file.
- Everyone with an account sees all boards. Only editors see the tables behind them.
- A shared board shows all its numbers to everyone who has the link.
- The links of your data are stored readable in the data file. Keep that file and its backups private.
