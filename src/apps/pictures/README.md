![Product photos with kitchens painted around them, some of them marked as good](/docs/pictures.jpg)

# Pictures

Inspired by [ComfyUI](https://github.com/comfyanonymous/ComfyUI), and written from scratch.

## What it does

- Gives many photos the same look. A **recipe** has steps, and every photo goes through them: cut out, background and size, light and colours, words, logo, larger and sharper.
- Paints a place for a product with AI, like a table in a bright kitchen. The product itself is laid on top as it was photographed, so nobody gets a different one than on the picture.
- Paints whole pictures from words, or paints over a photo in another style.
- Has ready recipes for online shops, places, brand colours, ads, clear backgrounds, small old pictures, and pictures from words. You can change every step, and move it up or down.
- Makes up to 8 versions of each picture. A person looks at them and marks the good ones, and the download has only these.
- Does all of it on your own computer. No photo is sent to anyone, and pictures cost nothing.

## Set it up

1. Start the program in the fast way, with `cargo run --release`. Without `--release` it is many times slower.
2. Sign in as an admin and open **Picture setup**. Download what you need: 179 MB for cutting out, 5 MB for larger pictures, and 4.3 GB for painting.
3. Open **Recipes**, choose **New recipe** and begin with a ready one.
4. Open **Pictures**, choose **New pictures** and give the recipe your photos.

```toml
[pictures]
keep_days = 0                  # sets are deleted after so many days, 0 keeps them
most_photos = 100              # in one set
most_megabytes = 500           # all photos of a set together
server = ""                    # a computer with a graphics card that paints, like "http://192.168.1.20:7860"
```

The photos and pictures are in the folder `pictures` next to the data file. Back it up together with the data file.

**Alerts** tell you when a set is ready to be checked.

Editors and admins make pictures and recipes. Recipes belong to the whole team. Private sets are seen only by who made them.

### Faster with a graphics card

Painting on this computer uses only the processor. If you have a computer with a graphics card, run [Stable Diffusion WebUI](https://github.com/AUTOMATIC1111/stable-diffusion-webui) or [Forge](https://github.com/lllyasviel/stable-diffusion-webui-forge) there with `--api --listen`, and write its address in `server`. Then the 4.3 GB aren't needed here. Keep that computer inside your own network, because it has no sign-in. Pictures from it are only checked for nudity when the painting files are on this computer, too.

## Words for the AI

Write in English, and say what is there, the light and the style: `grey stone shelf, green plants behind, morning light, blurred background, photo`. For a place, don't name your product, or the AI paints a second one next to it. Make 4 versions and take the best.

In a step, `{name}` becomes the name of the file, and `{about}` what you wrote about the photos. So a file called `Red cup.jpg` can get the words "New: Red cup".

## Before you publish

- Look at every picture. AI paints wrong hands, wrong letters and things that can't be.
- Don't make pictures of real people that they didn't agree to, and don't copy the style of a living artist or a brand.
- Many platforms and countries want you to say when a picture was made by a computer.
- Never let a painted picture promise something that the product doesn't have.

## For programs

Sign in first, like in the starter's guide.

| Address | What it does |
|---|---|
| `GET /api/picture-recipes` | Lists recipes |
| `POST /api/picture-recipes` | Makes one: `{"name", "png": false, "steps": [{"kind": "cut"}, {"kind": "frame", "width": 2000, "height": 2000, "back": "color", "color": "#ffffff", "fill": 85}]}` |
| `DELETE /api/picture-recipes/{id}` | Deletes it. Its pictures stay |
| `GET /api/pictures` | Lists sets |
| `POST /api/pictures` | Makes a set from a form with `recipe` and `files`, and if you like `name`, `about`, `versions` and `shared` |
| `GET /api/pictures/{id}` | One of them. Each of its `shots` has a `stage`: `waiting`, `done` or `failed` |
| `GET /api/pictures/{id}/{shot}` | The picture |
| `POST /api/pictures/{id}/{shot}` | Says what you think: `{"verdict": "good"}`, `bad` or `open` |
| `DELETE /api/pictures/{id}` | Deletes the set |

The kinds of steps are `cut`, `light`, `frame`, `larger`, `words`, `logo`, `make` and `repaint`. A frame has the `back` `color`, `fade`, `photo`, `scene` or `clear`.

## Know the limits

- On our computer with 16 threads and no graphics card, a photo with a white background took 3 seconds, and a painted picture 42 to 45. A small server takes much longer.
- Painting used up to 6 GB of memory. Plan a computer with 16 GB. The rest works with 4 GB.
- In our small test, most painted places fit the product and one of six didn't: the lamp stood in front of the table. That is why there are versions, and why a person chooses.
- The product keeps the light of its photo. A photo taken in soft, even light fits into more places than one with a flash.
- Cutting out finds the main thing. When a hand holds the product, the hand stays. Glass that you can see through keeps the old background in it.
- **Paint over** changes the thing itself, and doesn't always hit the style. Use it for ideas, not for products.
- The painter works at about 512 by 512 pixels, and the picture is made larger afterwards. It can't write words, and hands are often wrong. Use the step **Words** for text.
- The check for nudity makes mistakes in both directions. It doesn't look at the photos you add.
- Words on pictures can have Latin, Greek and Cyrillic letters. Arabic, Hindi or Chinese don't work yet.
- It opens JPG and PNG. Photos with sides over 4000 pixels are made smaller first. It makes no videos.
- It makes one picture after the other.
- The way over a computer with a graphics card was only tried with a pretend one. Send it a test picture before you promise anything.

## Who made the parts

- Cutting out uses [IS-Net](https://github.com/xuebinqin/DIS) (Apache 2.0), and larger pictures use [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN) (BSD). The check for nudity is by [Falconsai](https://huggingface.co/Falconsai/nsfw_image_detection) (Apache 2.0).
- Painting uses [LCM Dreamshaper v7](https://huggingface.co/SimianLuo/LCM_Dreamshaper_v7), which its makers offer under the MIT license. It was made from Stable Diffusion, whose own license forbids some uses, like harming people or giving medical advice. Read both before you sell pictures as a service.
- The letters are [Noto Sans](https://github.com/notofonts/latin-greek-cyrillic), under the SIL Open Font License, which is next to them in `src/letters`.
