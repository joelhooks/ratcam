# Desk cards

MCP tools that make an over-the-shoulder card for an offline desk clip. They run over stdio, open no port and don't touch the live camera.

| Tool | What it does | Cost |
|---|---|---|
| `words_draft` | Saves the script and every word that will be on a card, with sources | Free |
| `words_approve` | Records the owner's yes to that exact text | Free |
| `card_plan` | Checks the fields and builds the image prompt from your template | Free |
| `card_render` | Shows a dry run. With `send: true` it renders up to 4 images | About $0.08 an image, or $0.11 for a callback |
| `card_sheet` | Shows all the candidates for a photo card, framed and at 160 px wide | Free |
| `card_composite` | Adds the frame, bite, caption and shadow to the image you pick | Free |
| `card_data` | Draws a score, vote or count: a title over one big figure | Free |
| `card_preview` | Turns cues into frame numbers and shows each card on the shot | Free |

A callback card reuses the picked image from an earlier card and changes one thing.

## Run

```sh
uv run scripts/desk/server.py --work DIR --style DIR --executor COMMAND --account NAME --alarm-usd 5
uv run scripts/desk/test_cards.py      # no network, no money
```

- **`--work`** holds `<clip>/<card>/` folders and `spend.jsonl`. Keep it out of git.
- **`--style`** is your own private folder:
  - `prompt.txt` uses `{scene}`, `{odd_detail}`, `{accent}` and `{clear_surface}`.
  - `callback.txt` uses `{change}`.
  - `font.ttf` is the caption font. The house one is Barlow Condensed ExtraBold (OFL).
  - `shot.png` is optional: a still to preview on before the clip has been rendered.
- **`--executor`** is an Executor client command that can reach fal. It holds the credentials; these tools never see them.
- **`--account`** is the exact name of the fal account in Executor. If none or several match, nothing is sent.

Prompts go to an outside image service, so put nothing private in them.

## Words

Each clip has one `words.json`: every spoken line, and every word that will be on a card. The owner approves them all at once.

1. `words_draft` checks that each card fits, then returns the text to show the owner and its `sha256`. Every card needs a source, and so does every line with digits in it. Numbers spelled out as words aren't caught, so check those yourself.
2. When the owner says yes, `words_approve` records it with that `sha256` and a reference to where they said it.

`card_plan`, `card_composite` and `card_data` refuse card words that aren't in the approved file. `card_render` won't send without one. If a word changes, the approval stops counting until the owner approves again. The tools can't check who said yes; the reference is there so a person can.

## Money

- Each card id is sent once, ever. A failed or timed-out call is never retried, because it may have been charged. Check the image service, then plan a new card id.
- If the server is killed during a render, the card keeps `sent.json` with no `reply.json`. That card id is dead, even if the images were made.
- A failed download is different: call `card_render` again and it fetches the images already paid for.
- `--alarm-usd` is a line for a UTC day, not a cap. It never stops a render. A send that takes the day past it comes back with a `spend_note` for you to pass on. Everyone sharing a `--work` folder shares the total.
- `spend.jsonl` logs each send's estimate and the alarm line it ran with, then the real cost.

After a send, the picture is locked but the caption isn't. To fix a typo, get the new words approved, call `card_plan` with the same fields and the new caption, then `card_composite`. Both are free.

## Cues

A cue names a card and the word it lands on, such as `{"card": "vote", "line": 3, "word": "3-0"}`. `card_preview` finds the frame from the voice timings, so nobody works one out by hand. A card stays until the next one, or through `until_line` plus `extra_seconds`.

It reads these from the clip's folder:

- `timing.json`, from the voice step: `{"frames": 404, "lines": [{"text": "...", "starts": [...], "ends": [...]}]}`. Times are seconds from the start of the clip, one per character. The text must match the approved script exactly.
- `shot.mjpg` or `shot.mp4`, at 30 fps, if there is one. Otherwise it uses the style folder's `shot.png`. Previews on a video need `ffmpeg`.

It writes `preview.jpg`, with each card at its first and last frame, and `cues.json` for the renderer. Rows in `show` are `[card, first_frame, last_frame, "cut" | "slide"]`, counted from 0 with both ends included. `overlays` has the hash of each card.

## Handing a card to the renderer

`card_composite` and `card_data` write the same two files in the card's folder:

- `overlay.png`: 1920x1080, clear except for the card and its shadow, already in place. Straight alpha, so lay it with `frame * (1 - a) + colour * a`.
- `card.json`: `contract` version, `kind` (`photo` or `data`), every word drawn on the card in `text`, `words_sha256` for the approved words it was made from, `overlay_sha256`, `alpha`, `frame` and `box`. Photo cards add `pick`, `art_sha256` and `caption_changed_after_render`.

Check `overlay_sha256` before you lay it. The renderer decides when a card shows and how it moves. The box, bite, colours and shadow are fixed in `cards.py`, so every clip matches. A card has six words at most. Captions and titles take one or two rows and are refused if the capitals would be under 44 px; a figure is refused under 90 px. `→` is drawn as an arrow, and a score like `3-0` gets a proper dash.
