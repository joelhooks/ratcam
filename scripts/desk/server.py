# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.30.0", "numpy>=1.24", "pillow>=10.1"]
# ///
"""MCP server for the desk clip tools, over stdio. It opens no port.

uv run scripts/desk/server.py --work DIR --style DIR --executor COMMAND --account NAME [--alarm-usd 5]
                              [--voice COMMAND --voice-usd PRICE] [--renderer COMMAND --device NAME]
                              [--judge-url URL --judge-key-command COMMAND]
"""
import argparse
import asyncio
import json
import threading

from mcp import types
from mcp.server.lowlevel import Server
from mcp.server.stdio import stdio_server

import hear
import lipsync  # noqa: F401  first, because it holds numpy to a few cores
from cards import MAX_IMAGES, SLUG, Executor, Refused
from common import LEFT
from lipsync import LIMITS, SEARCH
from render import EARS, SHOTS, Renderer
from studio import MAX_CALLS, MAX_TAKES, Studio
from voice import Voice

NAME = {'type': 'string', 'pattern': f'^{SLUG.pattern}$'}


def text(limit, about):
    return {'type': 'string', 'minLength': 1, 'maxLength': limit, 'description': about}


LINE = {'type': 'integer', 'minimum': 1}
SHOT = {'type': 'string', 'enum': list(SHOTS), 'description': 'desk leaves room for a card. wide shows his paws. medium, near and close each go a little '
        'closer. tight is a hard punch-in for a reveal: it crops his ears, so no ear move can run while it is up.'}
MOMENT = {
    'line': {'type': 'integer', 'minimum': 0, 'description': 'Spoken line it starts on, from 1. 0 is the first frame.'},
    'word': text(100, 'Word or phrase it starts on. Leave out for the start of the line.'),
    'after': {'type': 'boolean', 'description': 'True to start as that word or line ends.'},
    'extra_seconds': {'type': 'number', 'minimum': -2, 'maximum': 10, 'description': 'Later than that, or earlier if negative.'}}
LIMIT = {'type': 'number', 'minimum': 0, 'maximum': SEARCH}
PATH = text(1000, 'Path on this machine.')
SOURCE = 'Where it comes from. For a joke with no claim in it, say so.'
TOOLS = {
    'words_draft': (
        'Save every spoken line and every word that will be on a card, then get the exact text to show the owner and its '
        'sha256. Any change cancels an earlier approval. Lines with digits and all card words need a source. '
        'If the voice will get a name or word wrong, respell it here, so the owner sees what the voice is given. Free.',
        ['clip', 'lines'],
        {'clip': NAME,
         'lines': {'type': 'array', 'minItems': 1, 'maxItems': 200, 'items': {
             'type': 'object', 'additionalProperties': False, 'required': ['text'],
             'properties': {'text': text(600, 'One spoken line, word for word.'), 'source': text(500, SOURCE),
                            'respell': {'type': 'array', 'maxItems': 20, 'description': 'How to say a word the voice gets wrong. The line and its timings keep the real word.', 'items': {
                                'type': 'object', 'additionalProperties': False, 'required': ['word', 'as'],
                                'properties': {'word': text(100, 'The word or phrase as written in the line, same capitals. It must be there once.'),
                                               'as': text(200, 'What the voice is given instead.')}}}}}},
         'cards': {'type': 'array', 'maxItems': 60, 'items': {
             'type': 'object', 'additionalProperties': False, 'required': ['text', 'source'],
             'properties': {'text': {'type': 'array', 'minItems': 1, 'maxItems': 2, 'items': text(60, 'Words on the card.'),
                                     'description': '[caption] for a photo card, or [title, figure] for a data card.'},
                            'source': text(500, SOURCE)}}}}),
    'words_approve': (
        'Record that the owner said yes to the exact text words_draft returned. Never call it without that yes.',
        ['clip', 'sha256', 'reference'],
        {'clip': NAME, 'sha256': {'type': 'string', 'pattern': '^[0-9a-f]{64}$'},
         'reference': text(500, "The owner's words, and when and where they said them, so someone can check.")}),
    'card_plan': (
        'Plan one photo card and build its image prompt from the house template. Free. For a first card give scene, '
        'odd_detail, accent and clear_surface. For a callback give callback_to, callback_pick and change. '
        'After a send only the caption can change: repeat the other fields exactly. '
        'Text goes to an outside image service: nothing private.',
        ['clip', 'card', 'concept'],
        {'clip': NAME, 'card': NAME, 'concept': text(300, 'The joke in one or two sentences. Not sent.'),
         'caption': text(60, 'Words on the card, from the approved words. Leave out for no caption.'),
         'scene': text(900, 'One subject in one setting, described literally.'),
         'odd_detail': text(400, 'The one thing that is wrong.'),
         'accent': text(120, 'The object that carries the pink accent.'),
         'clear_surface': text(200, 'The plain surface across the bottom 25%.'),
         'callback_to': NAME, 'callback_pick': {'type': 'integer', 'minimum': 1, 'maximum': MAX_IMAGES},
         'change': text(900, 'The only thing that changes from the first card.')}),
    'card_render': (
        'Render a planned card. A dry run unless send is true. Sending needs approved words and costs money, and each card id can be sent once. '
        'If the reply has a spend_note, pass it to the owner. '
        'If a download fails, call again: it repeats only the download.',
        ['clip', 'card'],
        {'clip': NAME, 'card': NAME, 'count': {'type': 'integer', 'minimum': 1, 'maximum': MAX_IMAGES, 'default': MAX_IMAGES},
         'send': {'type': 'boolean', 'default': False}}),
    'card_sheet': (
        'Make one picture of all the rendered candidates for a photo card, each framed as it would appear and again at '
        '160 px wide. Use it to choose a pick. Free.',
        ['clip', 'card'], {'clip': NAME, 'card': NAME}),
    'card_preview': (
        'Turn cues into frame numbers from the voice timings, and show each card on the shot at its first and last frame. '
        'Refuses if the voice does not match the approved script. Writes preview.jpg and cues.json for the renderer. Free.',
        ['clip', 'cues'],
        {'clip': NAME, 'cues': {'type': 'array', 'minItems': 1, 'maxItems': 60, 'items': {
            'type': 'object', 'additionalProperties': False, 'required': ['card', 'line'], 'properties': {
                'card': NAME,
                'line': {'type': 'integer', 'minimum': 0, 'description': 'Spoken line the card arrives on, from 1. 0 is the first frame.'},
                'word': text(100, 'Word or phrase it lands on. Leave out for the start of the line.'),
                'until_line': {'type': 'integer', 'minimum': 1, 'description': 'Line it stays through. Leave out to stay until the next card.'},
                'until_word': text(100, 'Word or phrase in that line it stays through.'),
                'extra_seconds': {'type': 'number', 'minimum': 0, 'maximum': 10, 'description': 'How long it stays after that.'},
                'how': {'type': 'string', 'enum': ['cut', 'slide'], 'description': 'Only the first card may slide.'}}}}}),
    'card_composite': (
        'Frame the picked image with the house border, bite, caption and shadow. Writes a transparent 1920x1080 '
        'overlay.png and card.json. Free, and safe to repeat with another pick.',
        ['clip', 'card', 'pick'],
        {'clip': NAME, 'card': NAME, 'pick': {'type': 'integer', 'minimum': 1, 'maximum': MAX_IMAGES}}),
    'card_data': (
        'Draw a score, vote or count as a flat card: a title over one big figure, such as BLIND VOTE over 3-0. No image '
        'service is used. Writes the same overlay.png and card.json as card_composite. Free, and safe to repeat. '
        'Six words at most on the whole card, and only from the approved words.',
        ['clip', 'card', 'title', 'figure'],
        {'clip': NAME, 'card': NAME, 'title': text(60, 'What the figure is.'),
         'figure': text(16, 'The score, vote or count, such as 3-0, 47% or 12 OF 14.')}),
    'voice_take': (
        'Record takes of approved lines in the house voice. A dry run unless send is true. Sending needs approved words and costs money. '
        'takes is the number each line ends up with, so calling again buys only what is missing. For fresh takes, ask for a bigger number. '
        f'One send stops after {MAX_CALLS} calls or about 40 seconds; if still_missing is not empty, call again. '
        'If the reply has a spend_note, pass it to the owner. A take is one file per line in voice/, never edited. Listen before you pick.',
        ['clip'],
        {'clip': NAME, 'takes': {'type': 'integer', 'minimum': 1, 'maximum': MAX_TAKES, 'default': 4, 'description': 'How many takes each line should have in all.'},
         'lines': {'type': 'array', 'minItems': 1, 'maxItems': 200, 'items': LINE, 'description': 'Which lines, from 1. Leave out for all.'},
         'send': {'type': 'boolean', 'default': False}}),
    'voice_cut': (
        'Put one take of every line on the clip\'s clock, with the silence you choose before each. Trims, levels and adds silence; '
        'never cuts inside a take. Writes mix.wav and timing.json. A cut that changes anything sets the old cues, shot and film aside as old-*. Free.',
        ['clip', 'picks'],
        {'clip': NAME, 'picks': {'type': 'array', 'minItems': 1, 'maxItems': 200, 'description': 'One for each approved line, in order.', 'items': {
            'type': 'object', 'additionalProperties': False, 'required': ['take', 'gap_seconds'],
            'properties': {'take': {'type': 'integer', 'minimum': 1},
                           'gap_seconds': {'type': 'number', 'minimum': 0, 'maximum': 10, 'description': 'Silence before this line.'}}}},
         'tail_seconds': {'type': 'number', 'minimum': .1, 'maximum': 10, 'default': .47, 'description': 'Silence after the last line.'}}),
    'desk_render': (
        'Draw the rat saying the cut, with camera moves, open eyes and ear moves named by word. Only the desk shot leaves room for a card. '
        'Reports the frames he blinks on. Writes shot.mjpg and shot.json, so call card_preview again to see the cards on it. '
        'Slow: about two seconds for each second of clip. Free.',
        ['clip', 'moves'],
        {'clip': NAME,
         'moves': {'type': 'array', 'minItems': 1, 'maxItems': 60, 'description': 'In order. The first is at line 0.', 'items': {
             'type': 'object', 'additionalProperties': False, 'required': ['shot', 'line'],
             'properties': {'shot': SHOT, **MOMENT, 'creep_to': {**SHOT, 'description': 'Drift slowly to this framing until the next move.'}}}},
         'eyes_open': {'type': 'array', 'maxItems': 20, 'description': 'Stretches where he must not blink.', 'items': {
             'type': 'object', 'additionalProperties': False, 'required': ['line'],
             'properties': {**MOMENT, 'until_line': {**LINE, 'description': 'Line it lasts through. Leave out for the end of the clip.'},
                            'until_word': text(100, 'Word or phrase in that line it lasts through.')}}},
         'ears': {'type': 'array', 'maxItems': 60, 'description': 'Ear moves, timed to words. A few in a clip is plenty. Only the new ears can do these.', 'items': {
             'type': 'object', 'additionalProperties': False, 'required': ['move', 'line'],
             'properties': {'move': {'type': 'string', 'enum': list(EARS), 'description': 'up: they lift on the word, then settle. flick: a quick twitch. back: they flatten and stay there.'},
                            'ear': {'type': 'string', 'enum': ['left', 'right', 'both'], 'default': 'both', 'description': 'For up and flick. His left ear is on the right of the picture.'},
                            **MOMENT, 'until_line': {**LINE, 'description': 'For back: the line it lasts through. Leave out for the end of the clip.'},
                            'until_word': text(100, 'For back: word or phrase in that line it lasts through.')}}},
         'seed': {'type': 'integer', 'minimum': 0, 'default': 19, 'description': 'Another number moves his blinks and glances.'},
         'hands': {'type': 'boolean', 'default': True, 'description': 'False keeps his paws still, for tight shots.'}}),
    'producer_cut': (
        'Make the finished film: cards on the shot at their cues, with the sound. Refuses if any part was made from other words, another cut or '
        'another card, or if a card is up when the camera is off the desk shot. Writes clip.mp4, clip.json and check.jpg, a sheet of the moments '
        'to look at. Watch the film with sound before anyone else sees it. Free.',
        ['clip'],
        {'clip': NAME, 'no_cards': {'type': 'boolean', 'default': False, 'description': 'True only for a clip whose approved words have no cards.'}}),
    'review_lipsync': (
        'Check that the mouth keeps time with the voice, on a clip made here or any film with a talking face. Measures how early or late the sound is, '
        'for the whole film and for each section, from the picture and the sound. A mouth that talks while nothing is heard makes it unclear. Flags M, B and P said with open lips, and a mouth that hangs open in silence. '
        f'With judge true it also sends the sound and pictures of the mouth to {hear.MODEL}, which listens and gives a verdict for every second; that leaves this machine and can take '
        'a minute or two, and calling again picks up a saved reply. Positive is sound early. unclear means it could not tell, and is not a pass. Writes a report, all the numbers, and a picture of what it took for the mouth: look at that one. Free without the judge.',
        [],
        {'clip': {**NAME, 'description': 'A clip made here. Or give film.'},
         'film': {**PATH, 'description': 'Path of any other film with sound.'},
         'timing': {**PATH, 'description': 'timing.json for the voice, needed to check M, B and P. A clip made here has its own.'},
         'driver': {**PATH, 'description': 'JSON lines with one row of jaw and viseme channels for each frame, if the film was made from one.'},
         'out': {**PATH, 'description': "Folder for the report. Leave out for the film's own folder."},
         'judge': {'type': 'boolean', 'default': False},
         'audio_delay_ms': {'type': 'number', 'minimum': -SEARCH, 'maximum': SEARCH, 'default': 0,
                            'description': 'How much later the sound reaches people than the file has it, such as the extra delay on a call.'},
         'section_seconds': {'type': 'number', 'minimum': 1, 'maximum': 60, 'default': 2},
         'mouth': {'type': 'array', 'minItems': 4, 'maxItems': 4, 'items': {'type': 'number', 'minimum': 0, 'maximum': 1},
                   'description': "[left, top, right, bottom] from 0 to 1, if the mouth can't be found."},
         'offset_ms': {**LIMIT, 'default': LIMITS['offset_ms'], 'description': 'The whole film passes within this, early or late.'},
         'section_lead_ms': {**LIMIT, 'default': LIMITS['section_lead_ms'], 'description': 'No section may have the sound earlier than this.'},
         'section_lag_ms': {**LIMIT, 'default': LIMITS['section_lag_ms'], 'description': 'No section may have the sound later than this.'},
         'phrase_slip_ms': {**LIMIT, 'default': LIMITS['phrase_slip_ms'], 'description': 'No spoken phrase may be further than this from the rest of the film.'}}),
}


def application(desk):
    server = Server('ratcam-desk-cards')

    @server.list_tools()
    async def tools():
        return [types.Tool(name=name, description=about, inputSchema={
            'type': 'object', 'additionalProperties': False, 'required': required, 'properties': fields,
        }) for name, (about, required, fields) in TOOLS.items() if hasattr(desk, name)]

    @server.call_tool()
    async def call(name, arguments):
        if name not in TOOLS or not hasattr(desk, name):
            raise ValueError('unknown tool')
        left = threading.Event()
        LEFT.set(left)
        try:
            # A thread keeps the server answering, and finishes saving a paid reply if the caller leaves.
            result = await asyncio.to_thread(getattr(desk, name), **arguments)
        except asyncio.CancelledError:
            left.set()                  # so nothing more is bought for a caller who has gone
            raise
        except Refused as e:
            return types.CallToolResult(isError=True, content=[types.TextContent(type='text', text=str(e))])
        return [types.TextContent(type='text', text=json.dumps(result, ensure_ascii=False))]

    return server


async def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('--work', required=True, help='private folder for plans, art and overlays')
    cli.add_argument('--style', required=True, help='private folder with prompt.txt, callback.txt and font.ttf')
    cli.add_argument('--executor', required=True, help='Executor client command that can reach fal')
    cli.add_argument('--account', required=True, help='name of the fal account in Executor')
    cli.add_argument('--alarm-usd', type=float, default=5., help='note any send that takes a UTC day past this; never blocks')
    cli.add_argument('--voice', help='command that speaks one line; see README.md')
    cli.add_argument('--voice-usd', type=float, help='what that voice costs for 1,000 characters, for the spending log')
    cli.add_argument('--renderer', help='command that runs the replay; see README.md')
    cli.add_argument('--device', help='the device the renderer must say it drew on')
    cli.add_argument('--judge-url', help=f'Responses API address that reaches {hear.MODEL}, for review_lipsync')
    cli.add_argument('--judge-key-command', help='command that prints the key for it')
    a = cli.parse_args()
    if a.voice and not (a.voice_usd is not None and 0 <= a.voice_usd < float('inf')):
        cli.error('--voice needs --voice-usd, so its spending can be logged')
    if a.renderer and not a.device:
        cli.error('--renderer needs --device, so a shot drawn on anything else is refused')
    try:
        listener = a.judge_url and hear.Listener(a.judge_url, a.judge_key_command)
    except ValueError as e:
        cli.error(str(e))
    server = application(Studio(a.work, a.style, Executor(a.executor, a.account), a.alarm_usd,
                                voice=a.voice and Voice(a.voice, a.voice_usd), renderer=a.renderer and Renderer(a.renderer, a.device),
                                listener=listener))
    async with stdio_server() as (r, w):
        await server.run(r, w, server.create_initialization_options())


if __name__ == '__main__':
    asyncio.run(main())
