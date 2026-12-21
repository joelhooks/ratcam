"""Streamable HTTP MCP app factory. No listener or remote lifecycle endpoint."""
from contextlib import asynccontextmanager
from secrets import compare_digest

from mcp import types
from mcp.server.lowlevel import Server
from mcp.server.streamable_http_manager import StreamableHTTPSessionManager
from mcp.server.transport_security import TransportSecuritySettings
from starlette.applications import Starlette
from starlette.datastructures import Headers
from starlette.responses import Response
from starlette.routing import Route

from guard import Booth, TOOLS


def application(booth: Booth, host: str, bearer: bytes):
    if len(bearer) < 32 or not host or '*' in host:
        raise ValueError('require an exact host and a provisioned bearer')
    server = Server('ratcam-booth')

    @server.list_tools()
    async def tools():
        return [types.Tool(name=name, description=description, inputSchema={
            'type': 'object', 'additionalProperties': False, 'required': list(fields),
            'properties': {k: {'type': 'string', 'enum': list(v)} for k, v in fields.items()},
        }) for name, (description, fields) in TOOLS.items()]

    @server.call_tool()
    async def cue(name, arguments):
        # Recheck at dispatch: transport parsing may cross call boundaries.
        request = server.request_context.request
        return booth.submit(request.headers['x-ratcam-call'], name, arguments)

    manager = StreamableHTTPSessionManager(
        app=server, json_response=True, stateless=True, max_request_body_size=8192,
        security_settings=TransportSecuritySettings(
            enable_dns_rebinding_protection=True, allowed_hosts=[host], allowed_origins=[]),
    )

    @asynccontextmanager
    async def lifespan(_app):
        async with manager.run():
            yield

    class Endpoint:
        async def __call__(self, scope, receive, send):
            headers = Headers(scope=scope)
            keys = headers.getlist('authorization')
            ids = headers.getlist('x-ratcam-call')
            if headers.getlist('host') != [host] or 'origin' in headers:
                response = Response(status_code=403)
            elif len(keys) != 1 or not compare_digest(keys[0].encode('latin1'), b'Bearer ' + bearer):
                response = Response(status_code=401)
            elif len(ids) != 1 or not booth.active(ids[0]):
                response = Response(status_code=403)
            else:
                return await manager.handle_request(scope, receive, send)
            await response(scope, receive, send)

    app = Starlette(routes=[Route('/mcp', Endpoint(), methods=['POST'])], lifespan=lifespan)
    app.router.redirect_slashes = False
    return app
