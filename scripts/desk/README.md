# Desk clips

MCP tools that make an offline desk clip: the words, an over-the-shoulder card, the voice, the picture and the finished film. They run over stdio, open no port and don't touch the live camera.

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
| `voice_take` | Shows a dry run. With `send: true` it records takes of the approved lines | `--voice-usd` for each 1,000 characters |
| `voice_cut` | Puts one take of each line on the clip's clock, with the gaps you choose | Free |
| `desk_render` | Draws the rat saying the cut, with camera moves named by word | Free, but slow |
| `producer_cut` | Lays the cards on the shot, adds the sound and checks the film | Free |
| `review_lipsync` | Measures whether the mouth keeps time with the voice, on this clip or any film. With `judge: true` a model that can hear checks it too | Free, or model calls with the judge |

A callback card reuses the picked image from an earlier card and changes one thing.

## Run

```sh
uv run scripts/desk/server.py --work DIR --style DIR --executor COMMAND --account NAME --alarm-usd 5 \
                              --voice COMMAND --voice-usd PRICE --renderer COMMAND --device NAME \
                              --judge-url URL --judge-key-command COMMAND
uv run scripts/desk/test_cards.py      # no network, no money
uv run scripts/desk/test_clip.py       # the same, and no renderer
uv run scripts/desk/test_lipsync.py    # the same, on films it draws itself
```

- **`--work`** holds `<clip>/<card>/` folders and `spend.jsonl`. Keep it out of git.
- **`--style`** is your own private folder:
  - `prompt.txt` uses `{scene}`, `{odd_detail}`, `{accent}` and `{clear_surface}`.
  - `callback.txt` uses `{change}`.
  - `font.ttf` is the caption font. The house one is Barlow Condensed ExtraBold (OFL).
  - `shot.png` is optional: a still to preview on before the clip has been rendered.
  - `settings.json` is optional: replay settings for your rat, laid over the usual ones. Ear moves need `"new_ears": true` in it, and a renderer that has those ears.
- **`--executor`** is an Executor client command that can reach fal. It holds the credentials; these tools never see them.
- **`--account`** is the exact name of the fal account in Executor. If none or several match, nothing is sent.
- **`--voice`** and **`--renderer`** are your own commands, described below. Leave them out and the other tools still work.
- **`--voice-usd`** is what that voice costs for 1,000 characters, so its spending is logged with the rest.
- **`--judge-url`** and **`--judge-key-command`** are for `review_lipsync` with `judge: true`: a Responses API address, and a command that prints its key.
- **`--device`** is the device the renderer must say it drew on. A shot drawn on anything else is refused.

Prompts go to an outside image service, so put nothing private in them.

## Words

Each clip has one `words.json`: every spoken line, how the voice is told to say it, and every word that will be on a card. The owner approves them all at once.

1. `words_draft` checks that each card fits, then returns the text to show the owner and its `sha256`. Every card needs a source, and so does every line with digits in it. Numbers spelled out as words aren't caught, so check those yourself.
2. When the owner says yes, `words_approve` records it with that `sha256` and a reference to where they said it.

`card_plan`, `card_composite` and `card_data` refuse card words that aren't in the approved file. `card_render` won't send without one. If a word changes, the approval stops counting until the owner approves again. The tools can't check who said yes; the reference is there so a person can.

If the voice will get a word wrong, give that line a `respell`, such as `[{"word": "Niko", "as": "Neeko"}]`. The owner sees what the voice is given, and a new respelling needs a new yes, because anything could be said that way. The line itself and its timings keep the real word.

## Money

- Each card id is sent once, ever. A failed or timed-out call is never retried, because it may have been charged. Check the image service, then plan a new card id.
- If the server is killed during a render, the card keeps `sent.json` with no `reply.json`. That card id is dead, even if the images were made.
- A failed download is different: call `card_render` again and it fetches the images already paid for.
- `voice_take` is different, because a take is cheap and one often isn't enough. `takes` is how many each line ends up with, so calling again after a timeout buys only what is missing. One send stops after 40 calls or about 40 seconds, or when the caller cancels, and lists what is `still_missing`. A reply that can't be used was still paid for, so it is kept and counted.
- `--alarm-usd` is a line for a UTC day, not a cap. It never stops a send. A send that takes the day past it comes back with a `spend_note` for you to pass on. Everyone sharing a `--work` folder shares the total.
- `spend.jsonl` logs each send's estimate and the alarm line it ran with, then the real cost. A voice call has only the estimate, unless the voice said it was busy and did nothing.

After a send, the picture is locked but the caption isn't. To fix a typo, get the new words approved, call `card_plan` with the same fields and the new caption, then `card_composite`. Both are free.

## Cues

A cue names a card and the word it lands on, such as `{"card": "vote", "line": 3, "word": "3-0"}`. `card_preview` finds the frame from the voice timings, so nobody works one out by hand. A card stays until the next one, or through `until_line` plus `extra_seconds`.

It reads these from the clip's folder:

- `timing.json`, from the voice step: `{"frames": 404, "lines": [{"text": "...", "starts": [...], "ends": [...]}]}`. Times are seconds from the start of the clip, one per character. The text must match the approved script exactly.
- `shot.mjpg` or `shot.mp4`, at 30 fps, if there is one. Otherwise it uses the style folder's `shot.png`. Previews on a video need `ffmpeg`.

It writes `preview.jpg`, with each card at its first and last frame, and `cues.json` for the renderer. Rows in `show` are `[card, first_frame, last_frame, "cut" | "slide"]`, counted from 0 with both ends included. `overlays` has the hash of each card. If the reply has `notes`, act on them: they cover what the picture can't show, such as a card still up when the camera moves in.

## Handing a card to the renderer

`card_composite` and `card_data` write the same two files in the card's folder:

- `overlay.png`: 1920x1080, clear except for the card and its shadow, already in place. Straight alpha, so lay it with `frame * (1 - a) + colour * a`.
- `card.json`: `contract` version, `kind` (`photo` or `data`), every word drawn on the card in `text`, `words_sha256` for the approved words it was made from, `overlay_sha256`, `alpha`, `frame` and `box`. Photo cards add `pick`, `art_sha256` and `caption_changed_after_render`.

Check `overlay_sha256` before you lay it. The renderer decides when a card shows and how it moves. The box, bite, colours and shadow are fixed in `cards.py`, so every clip matches. A card has six words at most. Captions and titles take one or two rows and are refused if the capitals would be under 44 px; a figure is refused under 90 px. `→` is drawn as an arrow, and a score like `3-0` gets a proper dash.

## Voice, picture and film

The order is `voice_take`, `voice_cut`, then `card_preview` and `desk_render` in either order, then `producer_cut`. These steps need `ffmpeg`.

1. **`voice_take`** says exactly the approved lines, and won't send without an approval. The voice's reply is saved before anything reads it, then kept as `voice/LINE-TAKE.audio` with its timings. A later call never replaces one. A respelled line is listed in `listen_for`, because no tool here can hear whether it came out right.
2. **`voice_cut`** takes one pick and one gap for each line. It trims the silence, levels each line and never cuts inside a take. It writes `mix.wav` and `timing.json`. If the cut changed, the old cues, shot and film are set aside as `old-*`; only the newest old copy is kept.
3. **`desk_render`** draws the picture. A move names a shot and the word it starts on, such as `{"shot": "close", "line": 4}`. The shots are `desk`, `wide`, `medium`, `near`, `close` and `tight`, and only `desk` leaves room for a card. `tight` is a hard punch-in for a reveal. It crops his ears on purpose, so an ear move that would run while it is up is refused. The others leave room above a lifted ear. They are framed for our rat; check `SHOTS` in `render.py` against yours. `creep_to` drifts slowly to another framing. `eyes_open` holds off blinks over a stretch. The report lists the frames he blinked on, read from what was drawn. `ears` moves his ears on a word: `up` lifts them and lets them settle, `flick` is a quick twitch, and `back` flattens them until `until_line`, or for the rest of the clip. `up` and `flick` can move just his `left` or `right` ear; his left is on the right of the picture.
4. **`producer_cut`** writes `clip.mp4` (1920x1080, 30 fps), `clip.json` and `check.jpg`, a sheet of every card change, camera move, hold and ear move. It refuses if any part was made from other words, another cut or a card that changed since, if a card is up while the camera is off the desk shot, or if other words were approved while it ran. Approved card words that no card shows are listed in `approved_but_not_shown`. `clip.json` records the film's hash, the approval, and where every part came from.

A film that passes is put together correctly. Someone still has to watch it with the sound on before it goes anywhere.

## Lip sync

`review_lipsync` takes a `clip` made here, or a `film` path with optional `timing` and `driver` paths. It writes three files beside the film, or in `out`: a short report (`.md`), every number (`.json`) and a picture of what it took for the mouth (`.jpg`). They are called `lipsync-FILM-HASH`, so two films in one folder keep their own. Without the server:

```sh
uv run scripts/desk/lipsync.py FILM.mp4 [--timing timing.json] [--driver driver.jsonl] [--out FOLDER] \
                                        [--judge --judge-url URL --judge-key-command COMMAND]
```

**The sign:** positive means the sound is early, so it leads the mouth. That is the convention in ITU-R BT.1359.

**The number.** It finds the patch of picture that darkens in time with the voice, which is the inside of the mouth. It lines that up with how loud the speech is, for the whole film and for each 2 seconds. After a hard cut it finds the mouth again. It also measures each phrase by itself, and looks up to a second away, so one slipped line isn't outvoted by the good ones round it. The result is always what a viewer sees and hears, so a fault made while putting the film together shows up. Test films with a known shift read back within one frame.

- A `driver` (one JSON row per frame, with `channels` such as `jaw_open` and `viseme_m`) is measured as well. If the film doesn't follow it, a note says by how much. If no mouth can be followed in the picture, the driver is measured alone, and then the film can fail but never pass.
- `audio_delay_ms` moves the sound later before anything is measured or heard. Use it for a call, where the sound arrives later than the file has it.
- A mouth is only accepted if it fits the voice clearly better than chance. Shots of a few seconds often don't, so a clip that ends on a short close shot can come out `unclear`.
- If the mouth isn't found, give `mouth` as `[left, top, right, bottom]`, from 0 to 1. The inside of the mouth has to be darker than the face.
- **Look at the picture it saves.** It follows whatever darkens in time with the voice. A chin shadow or a paw that moves on each word would do, and then a still mouth could pass.

**The verdict** is `pass`, `fail` or `unclear`. Unclear means it couldn't tell, and is not a pass. One section or phrase with half a second of speech or more that can't be measured is enough. A phrase is the speech between two pauses. A shorter one, such as a single word, is too little to measure by itself, so one that slipped can be missed. The report says how much speech that was.

| Check | Passes when | Argument |
|---|---|---|
| Picture | A mouth is seen to move with the voice | |
| Whole film | The sound is within 45 ms, early or late | `offset_ms` |
| Each section | The sound is at most 45 ms early | `section_lead_ms` |
| Each section | The sound is at most 125 ms late | `section_lag_ms` |
| Each phrase | It is within 100 ms of the rest of the film | `phrase_slip_ms` |
| Silence | The mouth opens for less than 0.2 s in any second when nothing is heard. If it opens for longer, the film is `unclear`: a line may have been lost, or have slipped | |

The section limits are where BT.1359 says people start to notice: sound about 45 ms early, but not until about 125 ms late.

**What a pass doesn't prove:**

- **That no line slipped.** In trials on two real clips, one phrase at a time was moved by 150 to 800 ms. Of the phrases with half a second of speech or more, 3 of 210 still passed. Of the shorter ones, 13 of 40 did.
- **That no line was lost.** With the sound of one phrase taken out, 1 of 25 passed, a short word. The settings were chosen on these same clips, so expect a little worse on new ones.
- **Much at all, over steady noise.** Phrases are found by the pauses between them, and a pause has to be about 31 dB quieter than the loud parts. With room noise or music above that, the whole film can count as one phrase. Then only overlapping pieces of 1.3 s are left to catch a slip, up to 500 ms, and a piece that doesn't match well is dropped without a word. The silence check has nothing to watch either. If the report says "1 of 1 phrases" or "0 s of silence" for a film with several lines, don't lean on the pass.
- **That 0 ms looks right.** Known shifts are read back correctly, but nobody has checked by eye where zero is on real footage. A mouth often opens a little before the sound, so the number could be out by a steady 20 or 30 ms.

**Flags** never change the verdict. They are M, B and P sounds where the lips don't shut, and a mouth left open for 0.3 s after the last word. The first needs `timing`, which has the time of every letter. Open and shut are judged against how wide and narrow the mouth gets in that shot, so the report gives the narrowest it got. It also lists sounds where the driver and the picture disagree. Letters aren't sounds, so a silent one can be flagged by mistake; the common ones are left out. The check is a lenient one: under 30% open counts as shut, and so does a dip a frame or so to either side. Sounds said while no mouth can be seen are not checked, and the report counts them.

**The judge** is off unless `judge` is true, and it is the only part that sends anything off the machine. It sends the sound and 15 stills of the mouth a second to `gpt-6.3-astra`, because the API takes sound and pictures but not video. The stills are cropped close round the mouth. Where no mouth was found, no picture is sent. The model writes down what it hears and when the mouth moves, and gives a verdict for every second.

- No other model is ever used in its place. If it can't answer, the report says why and the number still stands.
- The measured report is written before the judge is asked, so nothing that goes wrong there can lose it.
- The raw reply is saved before anything reads it, and every call is logged in `lipsync-calls.jsonl`. Each reply has its own file, named for the film and the exact question, and none is ever written over. A question that got a usable answer is never sent again, so if your client gives up waiting, call again. After an unusable answer the question is asked again.
- In a blind trial on one 13-second clip it caught sound moved 300 ms either way and 120 ms early, but called 120 ms late in sync. Its own times for each phrase were up to 90 ms out. So the measured number is the gate, and the judge is advice.
- If the two disagree, or say it is wrong in opposite directions, `agree` is false and the report says so. Someone should watch it.

### The two commands

What they print goes to `voice.log` and `render.log` in the clip's folder, readable only by you. The caller is told the exit code and never the output, which could name hosts or voice ids. Exit 75 means busy, and that nothing was done or charged. A command that runs too long is stopped, with everything it started.

- **`--voice COMMAND`** reads `{"text": "..."}` on stdin and prints `{"audio": "<base64>", "characters": [...], "starts": [...], "ends": [...]}`. Times are seconds from the start of the audio, one per character. It owns the voice, the model and the key. These tools never see the key.
- **`--renderer COMMAND`** is called as `COMMAND TAKE.json NEW_FOLDER 1920x1080`. It runs `ratcam live --replay TAKE.json --out NEW_FOLDER --size 1920x1080 --fps 30` wherever your GPU is, and leaves `frames.mjpg` and `trace.jsonl` in the new folder. It must print `device: NAME` for the device it really drew on. If that isn't `--device`, the shot is refused and the last one stays, because a software fallback looks different. With ear moves, `TAKE.json` also has `ears`: one `[left_up, right_up, back]` row for each frame, 0 to 1. What a full lift looks like is up to your renderer; check that it can be seen at the size people will watch. The replay published here has no `new_ears` setting or `ears` track yet and refuses both, so your command has to pass them on to a renderer that does.

Frame files are large: about 0.8 MB a frame at `--quality 97`, and 1.9 MB at 100.
