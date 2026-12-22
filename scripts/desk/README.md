# Desk cards

Three MCP tools that make an over-the-shoulder card for an offline desk clip. They run over stdio, open no port and don't touch the live camera.

| Tool | What it does | Cost |
|---|---|---|
| `card_plan` | Checks the fields and builds the image prompt from your template | Free |
| `card_render` | Shows a dry run. With `send: true` it renders up to 4 images | About $0.08 an image, or $0.11 for a callback |
| `card_composite` | Adds the frame, bite, caption and shadow to the image you pick | Free |

A callback card reuses the picked image from an earlier card and changes one thing.

## Run

```sh
uv run scripts/desk/server.py --work DIR --style DIR --executor COMMAND --daily-usd 5
uv run scripts/desk/test_cards.py      # no network, no money
```

- **`--work`** holds `<clip>/<card>/` folders and `spend.jsonl`. Keep it out of git.
- **`--style`** is your own private folder:
  - `prompt.txt` uses `{scene}`, `{odd_detail}`, `{accent}` and `{clear_surface}`.
  - `callback.txt` uses `{change}`.
  - `font.ttf` is the caption font. The house one is Barlow Condensed ExtraBold (OFL).
- **`--executor`** is an Executor client command that can reach fal. It holds the credentials; these tools never see them.

Prompts go to an outside image service, so put nothing private in them.

## Money

- Each card id is sent once, ever. A failed or timed-out call is never retried, because it may have been charged. Check the image service, then plan a new card id.
- A failed download is different: call `card_render` again and it fetches the images already paid for.
- `--daily-usd` caps a UTC day for everyone sharing the same `--work` folder. Each send reserves its estimated cost, then records the real one.

## Handing a card to the renderer

`card_composite` writes two files next to the art:

- `overlay.png`: 1920x1080, clear except for the card and its shadow, already in place. Straight alpha, so lay it with `frame * (1 - a) + colour * a`.
- `card.json`: caption, pick, box, and the SHA-256 of the art and the overlay.

The renderer decides when a card shows and how it moves. The box, bite, colours and shadow are fixed in `cards.py`, so every clip matches. Captions are six words at most on one or two rows, and are refused if the capitals would be under 44 px. `→` is drawn as a pink arrow.
