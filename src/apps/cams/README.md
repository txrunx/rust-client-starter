![The cameras of a workshop with their last visits](/docs/cams.jpg)

# Cameras

Watch network cameras in the browser, keep what matters, and get a message when a person comes, not when a branch moves in the wind. Everything runs on your own computer. No picture goes to a cloud.

Inspired by [Frigate](https://github.com/blakeblackshear/frigate), and written from scratch.

## What it does

- **Live pictures** of all cameras on one page. The pages need no JavaScript.
- **Knows who comes.** People, cars, vans, buses, motorbikes, bicycles, dogs, cats and more. For each camera you choose what counts.
- **Visits.** Each one gets a picture and a short film that begins five seconds before. People who are there together are one visit. A long one goes on in a new film every three minutes. Look for them by camera, kind and day, and keep the important ones.
- **Areas.** Mark fields on the picture, like "Driveway". Only what stands there counts, so the road behind the fence stays quiet.
- **Messages** to the team by webhook, for the kinds and hours you choose, for example people between 22:00 and 06:00. You also hear when a camera has had no picture for a minute.
- **Recordings.** A camera can keep everything, in films of five minutes, sorted by day and hour.
- **Cleans up after itself.** Films go after some days, or earlier when the room gets short. Visits that somebody kept stay.
- **Starts automations.** With the automations app, "a camera sees somebody" can start any steps you like.

## Set it up

1. Open **Cameras** and download what recognises people and things (36 MB, once). Cameras work without it, but then they only show and record.
2. Choose **New camera**. Its manual says the address, often like `rtsp://192.168.1.20:554/stream2`. Most cameras have a large and a small stream: take the small one, with 640 to 1280 dots across. Cameras that only give single pictures work with their `http://` address.
3. Choose what counts, and mark areas if a street or a neighbour is in the picture.
4. Turn on alerts to get messages.

Fill in `[cams]` in `client.toml`:

| Setting | What it does |
| --- | --- |
| `folder` | Where films and pictures go. Empty: next to the data file |
| `keep_visits` | Days that visits stay |
| `keep_recordings` | Days that everything else stays |
| `most_gigabytes` | Room for all cameras together. The oldest films go first |
| `is_quick` | A smaller model that looks about twice as fast and misses more. Download it on the page after you change this |

Use a release build (`cargo run --release`). A debug build is far too slow for this.

## People have rights

- Put up a sign that people see before they are filmed. It says who films, and why.
- Film your own ground. Streets, neighbours, toilets, changing rooms and places where people rest are off limits. For cameras at work, many countries ask for more, such as the consent of the staff. Ask someone who knows the law where you are.
- Keep films only as long as you need them. The settings do it for you.
- This program doesn't recognise faces, and doesn't know who somebody is.

## For programs

| Address | What it does |
| --- | --- |
| `GET /api/cameras` | All cameras and how they are. Passwords are never shown |
| `POST /api/cameras` | A new one: `{"name": "Door", "address": "rtsp://…", "user": "…", "password": "…", "finds": ["person"]}` |
| `GET`, `PUT`, `DELETE /api/cameras/1` | Read, change or remove one. Send only what changes |
| `GET /cameras/1/now.jpg` | The newest picture. It is up to ten seconds old when nobody watches live |
| `GET /cameras/1/live` | The live picture, as motion JPEG |
| `GET /api/visits?camera=1&kind=person&day=2026-12-24` | Visits, the newest first |
| `PUT /api/visits/1` | `{"is_kept": true}` keeps one |
| `DELETE /api/visits/1` | Deletes one with its film |
| `GET /visits/1/clip.mp4`, `/visits/1/picture.jpg` | The film and the picture |

## Know the limits

- **Not an alarm system.** It can miss somebody, take a shadow for a person, or be off when the power is. Don't rely on it where lives or insurance depend on it.
- **Tried with real films from security cameras,** played by a pretend camera. It wasn't connected to a camera from a shop yet. Try yours before you promise anything.
- **Films are saved as they come.** Cameras that send H.265 give films that some browsers can't play, Firefox on older computers for example. Set the camera to H.264 if you can.
- **No sound.** It is left out on purpose, because many countries don't allow recording what people say.
- **How many cameras?** The program looks closely up to twice a second, only while something moves, and less often when the computer is busy. A busy shop and a car park together kept 1.2 of 16 processor cores of a laptop busy. The model never uses more than an eighth of the cores for all cameras.
- **It makes mistakes.** In a film of a full car park, six of seven visits were right. One was two parked cars that looked like one moving. Areas and a higher "How sure" help.
- **Film in the browser is private to people who sign in**, but on the way to a camera the password is often not encrypted. Keep cameras in a network of their own, and don't open them to the internet.
- **No heat pictures, no pan and tilt, no face or number plate recognition.**
- At most 64 cameras and 10 areas for each.

The models are YOLOX by Megvii, under the Apache 2.0 licence. The program downloads them from their own release page and checks that they are unchanged.
