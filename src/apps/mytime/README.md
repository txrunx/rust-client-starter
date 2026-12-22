![A work day with the time per hour, sorted into projects](/docs/mytime.jpg)

## What it does

- Writes down which program and window is in front on this Windows computer, and for how long.
- Stops when nobody uses the mouse or keyboard, when the screen is locked and when the computer sleeps.
- Sorts the time into projects by words in the program or window title, like "Harbor Bikes" or "Figma". New words work for the past too.
- Suggests words for time that isn't sorted yet, like the name of a website or a folder.
- Shows each day by the hour, and reports for weeks or months.
- Lets you add meetings and calls by hand. They replace what was recorded in those minutes, so nothing counts twice.
- Makes a file for Excel with the hours per day and project as decimals, like 1.25. Window titles are left out of it.
- Keeps windows with your private words as "Private", without program and title.

It is inspired by ActivityWatch and written from scratch.

## Start it

1. Set `utc_offset` in `client.toml` to your time zone, so the days begin at your midnight. It doesn't change by itself for summer time.
2. Open **Recording** and choose **Start recording**. Nothing is written down before that.
3. After a day, open **Time projects**, then **Sort time**.

To start it with Windows, press Win+R, type `shell:startup`, and put a shortcut to the program into that folder. In the shortcut's properties, set **Start in** to the folder with `client.toml`, and **Run** to **Minimized**.

```toml
[mytime]
away_minutes = 3               # without mouse and keyboard for this long, nobody is there
keep_days = 365                # older recordings are deleted
```

## Privacy

- Everything stays in one file on this computer. Nothing is sent anywhere.
- Only admins of the dashboard can see it. Keep `address` on `127.0.0.1`, so other computers can't open it.
- Window titles can hold names, subjects of emails and names of files. Anyone who can copy the data file can read them.
- Recording someone else needs their knowledge, and in many countries their consent or an agreement. Ask a lawyer before using it for staff.

## Know the limits

- Recording works on Windows only. On other systems, the pages work with time that you add by hand.
- It records the computer it runs on. It can't collect the time of several computers in one place.
- It sees window titles, not web addresses. Most websites put their name into the title.
- Watching a video or listening in a call without touching the mouse counts as away after 3 minutes. Raise `away_minutes`, or add the call by hand.
- A private window is only recognised if its title says so. Try it with your browser, because Chrome often doesn't say it. Then switch recording off first, or add a private word.
- If the power fails, up to 30 seconds are lost.
