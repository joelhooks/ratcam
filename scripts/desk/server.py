# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.30.0", "numpy>=1.24", "pillow>=10.1"]
# ///
"""MCP server for the desk card tools, over stdio. It opens no port.

uv run scripts/desk/server.py --work DIR --style DIR --executor COMMAND --account NAME [--daily-usd 5]
"""
import argparse
import asyncio
import json

from mcp import types
from mcp.server.lowlevel import Server
from mcp.server.stdio import stdio_server

from cards import MAX_IMAGES, SLUG, Desk, Executor, Refused

NAME = {'type': 'string', 'pattern': f'^{SLUG.pattern}$'}


def text(limit, about):
    return {'type': 'string', 'minLength': 1, 'maxLength': limit, 'description': about}


TOOLS = {
    'card_plan': (
        'Plan one photo card and build its image prompt from the house template. Free. For a first card give scene, '
        'odd_detail, accent and clear_surface. For a callback give callback_to, callback_pick and change. '
        'After a send only the caption can change: repeat the other fields exactly. '
        'Text goes to an outside image service: nothing private.',
        ['clip', 'card', 'concept'],
        {'clip': NAME, 'card': NAME, 'concept': text(300, 'The joke in one or two sentences. Not sent.'),
         'caption': text(60, 'Words on the card, six at most. Leave out for no caption.'),
         'scene': text(900, 'One subject in one setting, described literally.'),
         'odd_detail': text(400, 'The one thing that is wrong.'),
         'accent': text(120, 'The object that carries the pink accent.'),
         'clear_surface': text(200, 'The plain surface across the bottom 25%.'),
         'callback_to': NAME, 'callback_pick': {'type': 'integer', 'minimum': 1, 'maximum': MAX_IMAGES},
         'change': text(900, 'The only thing that changes from the first card.')}),
    'card_render': (
        'Render a planned card. A dry run unless send is true. Sending costs money, and each card id can be sent once. '
        'If a download fails, call again: it repeats only the download.',
        ['clip', 'card'],
        {'clip': NAME, 'card': NAME, 'count': {'type': 'integer', 'minimum': 1, 'maximum': MAX_IMAGES, 'default': MAX_IMAGES},
         'send': {'type': 'boolean', 'default': False}}),
    'card_composite': (
        'Frame the picked image with the house border, bite, caption and shadow. Writes a transparent 1920x1080 '
        'overlay.png and card.json. Free, and safe to repeat with another pick.',
        ['clip', 'card', 'pick'],
        {'clip': NAME, 'card': NAME, 'pick': {'type': 'integer', 'minimum': 1, 'maximum': MAX_IMAGES}}),
    'card_data': (
        'Draw a score, vote or count as a flat card: a title over one big figure, such as BLIND VOTE over 3-0. No image '
        'service is used. Writes the same overlay.png and card.json as card_composite. Free, and safe to repeat. '
        'Six words at most on the whole card. Only use numbers someone has checked.',
        ['clip', 'card', 'title', 'figure'],
        {'clip': NAME, 'card': NAME, 'title': text(60, 'What the figure is.'),
         'figure': text(16, 'The score, vote or count, such as 3-0, 47% or 12 OF 14.')}),
}


def application(desk):
    server = Server('ratcam-desk-cards')

    @server.list_tools()
    async def tools():
        return [types.Tool(name=name, description=about, inputSchema={
            'type': 'object', 'additionalProperties': False, 'required': required, 'properties': fields,
        }) for name, (about, required, fields) in TOOLS.items()]

    @server.call_tool()
    async def call(name, arguments):
        if name not in TOOLS:
            raise ValueError('unknown tool')
        try:
            # A thread keeps the server answering, and finishes saving a paid reply if the caller leaves.
            result = await asyncio.to_thread(getattr(desk, name), **arguments)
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
    cli.add_argument('--daily-usd', type=float, default=5.)
    a = cli.parse_args()
    server = application(Desk(a.work, a.style, Executor(a.executor, a.account), a.daily_usd))
    async with stdio_server() as (r, w):
        await server.run(r, w, server.create_initialization_options())


if __name__ == '__main__':
    asyncio.run(main())
