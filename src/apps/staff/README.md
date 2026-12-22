![Staff list with a leave request](/docs/staff.jpg)

## What it does

- Keeps a record for each person: job, team, leader, contact details, first and last day, working days.
- Lets people ask for leave on their phone or computer. Their leader, or whoever manages the staff list, approves or declines it.
- Shows what helps to decide: the days left, and who in the team is away at the same time.
- Counts holiday by working days, with half days, part-time weeks, public holidays and days carried over.
- Lets people clock in and out, with breaks and notes. Mistakes can be corrected, and it shows who did.
- Has a calendar of who is away, and hours per person and month.
- Downloads leave and hours as spreadsheets for payroll.
- Tells your team in Slack, Discord or any JSON webhook when someone asks for leave.

It is inspired by Frappe HR and written from scratch.

To let someone clock in, make an account for them under Users (viewer is enough) and choose it in their staff record.

## Who sees what

- **Viewers** see only their own time, and requests from their team if they lead one.
- **Editors** see and change all staff records, including the reason for leave. Give this role only to people who may see that.
- Nobody approves their own leave, except an admin.

If you run several apps in one dashboard, editors of the other apps see the staff records too. For strict privacy, run this app on its own.

## Know the limits

- It doesn't calculate pay, overtime or tax. Give the spreadsheets to your accountant.
- It doesn't check working time laws, like the longest day or the shortest break.
- People don't get an email about a decision. They see it on their page.
- Clocking in works from anywhere. There is no location check and no link to a card reader.
- The time zone has no daylight saving. Change `utc_offset` in `client.toml` twice a year if your country has it. Hours entered before are then shown one hour off.
- If you change the yearly holiday of a person, earlier years change too. Use a correction for a single year.
- There are no contracts, documents, reviews or job applications.
- You store personal data and sickness, so privacy law applies to you. Ask how long you must keep it and when to delete it.
