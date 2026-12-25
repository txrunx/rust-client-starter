![A bracket with its sizes, checks and price](/docs/cad.jpg)

# 3D parts

Design parts for 3D printing, laser cutting and the workshop on a web page. Describe what you need, or begin with a ready-made part, change its sizes, and save it as a file or a drawing. Customers can choose a size themselves and ask for the part.

Inspired by [Text-to-CAD](https://github.com/earthtojake/text-to-cad), and written from scratch.

## What it does

- **Ready-made parts.** A plate, an angle bracket, a box and its lid, a spacer, a flange, a wall hook, a cable clip, a phone stand and a name sign. Every size can be changed.
- **From a description.** Write "a holder for a 25 mm broom handle, to screw on a wall" and the AI builds it from steps. Say what should change, and it changes the part. What the AI writes has to build, or it gets the reason and tries again.
- **Sizes with names.** `width`, `wall`, `screw`. Steps use them in formulas like `width / 2 - wall`, so one number changes the whole part.
- **Steps that you can read.** Blocks, cylinders, cones, tubes, balls, hexagons, long holes, ramps, outlines, letters and holes for M2 to M12 screws. Add them or cut them away, in rows or on a circle.
- **Pictures from every side**, drawn on the server. The pages need no JavaScript.
- **Checks for 3D printing.** Does it fit into the printer? Are walls too thin? What hangs in the air, and would it print better on its side? Are there loose pieces?
- **Weight, time and price** for your materials and your prices.
- **Files.** 3MF and STL for 3D printing, DXF for laser and water cutting, and a drawing with three views, sizes and a list of holes as PDF.
- **A page for customers.** Send a link. Customers choose sizes within your limits, see the part and the price, and ask for it. Their request shows up under "Part requests", and one click makes a part with their sizes.

## Set it up

Fill in `[cad]` in `client.toml`:

| Setting | What it does |
| --- | --- |
| `bed` | Room in the 3D printer: width, depth and height in mm |
| `thinnest_wall` | Thinner walls get a warning, in mm |
| `speed` | Cubic millimetres that your printer makes in a second. Compare one real print with the estimate and correct it here |
| `currency`, `start_price`, `hour_price` | What preparing a piece and an hour of printing cost |
| `materials` | Name, density in g/cm³ and price for a kilogram |
| `most_per_month` | US dollars that the AI may cost in a month |

Everything but the AI works without a key. For the AI, set the environment variable `ANTHROPIC_API_KEY`, or use a server of your own with `[ai] base_url`.

Turn on alerts to get a message when a customer asks for a part.

## For programs

| Address | What it does |
| --- | --- |
| `GET /api/parts` | All parts |
| `POST /api/parts` | A new one: `{"name": "Box", "draft": "box"}`, `{"wish": "A hook for a bag"}`, or with `sizes` and `steps` |
| `GET`, `PUT`, `DELETE /api/parts/1` | Read, change or delete one. Send only what changes: `{"sizes": [{"name": "width", "value": "90"}]}` |
| `GET /api/parts/1/check` | Size, weight, time, price and what to look out for |
| `GET /parts/1/file.stl` | The file. Also `.3mf`, `.dxf` and `.pdf` |
| `GET /api/part-requests` | What customers asked for |

## Know the limits

- **Nobody checks strength.** The program doesn't calculate loads, heat or wear. When someone's safety depends on a part, an engineer has to check it.
- **Look at what the AI builds.** Check the drawing, and make one piece before you make many. Customers can only see such a part after a person has saved it.
- **No STEP files.** Round surfaces are made of small flat sides, at most 0.02 mm away from a true circle for diameters up to 200 mm. That is fine for printing and cutting. Machine shops that want a STEP file have to work from the drawing.
- **No round edges on top.** Blocks have round upright edges, but edges that lie flat stay sharp.
- **Threads** are not modelled. Holes are made for screws to go through, or for nuts.
- **Weight, time and price are estimates.** The slicer of your printer knows them exactly.
- **PDF drawings** can show Western European letters. Names in other scripts work everywhere else.
- Up to 60 steps, 400 copies in a step and 5 metres.

The letters are Noto Sans, under the SIL Open Font License in `src/letters`.
