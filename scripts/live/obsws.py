#!/usr/bin/env python3
"""Minimal obs-websocket v5 client, stdlib only, loopback only.

The password is read from OBS's own config (never argv, never printed).

  obsws.py call <RequestType> [JSON requestData]     print responseData as JSON
  obsws.py shot <source> <out.png> [width]           GetSourceScreenshot -> PNG file
  obsws.py setup [url]      add scene "RatCam Live" with Browser Source "ratcam-live" (idempotent)
  obsws.py live | still     program scene -> "RatCam Live" | back to "Scene" (the still picture)
  obsws.py remove           delete the scene and the input
"""
import base64, hashlib, json, os, socket, struct, sys

HOST, PORT = "127.0.0.1", 4455
CONF = os.path.expanduser("~/Library/Application Support/obs-studio/plugin_config/obs-websocket/config.json")


class WS:
    def __init__(self):
        self.s = socket.create_connection((HOST, PORT), timeout=10)
        key = base64.b64encode(os.urandom(16)).decode()
        self.s.sendall((f"GET / HTTP/1.1\r\nHost: {HOST}:{PORT}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                        f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: obswebsocket.json\r\n\r\n").encode())
        buf = b""
        while b"\r\n\r\n" not in buf:
            buf += self.s.recv(4096)
        head, self.rest = buf.split(b"\r\n\r\n", 1)
        if b" 101 " not in head.split(b"\r\n")[0]:
            raise SystemExit("obs-websocket handshake failed")

    def _read(self, n):
        while len(self.rest) < n:
            chunk = self.s.recv(65536)
            if not chunk:
                raise SystemExit("obs-websocket closed")
            self.rest += chunk
        out, self.rest = self.rest[:n], self.rest[n:]
        return out

    def recv(self):
        data = b""
        while True:
            b0, b1 = self._read(2)
            n = b1 & 0x7F
            if n == 126:
                n = struct.unpack(">H", self._read(2))[0]
            elif n == 127:
                n = struct.unpack(">Q", self._read(8))[0]
            data += self._read(n)
            if b0 & 0x80:
                return json.loads(data)

    def close(self):
        try:
            self.s.sendall(bytes([0x88, 0x82]) + b"\0\0\0\0" + struct.pack(">H", 1000))
            self.s.close()
        except OSError:
            pass

    def send(self, obj):
        p = json.dumps(obj).encode()
        mask = os.urandom(4)
        hdr = bytes([0x81])
        if len(p) < 126:
            hdr += bytes([0x80 | len(p)])
        elif len(p) < 65536:
            hdr += bytes([0x80 | 126]) + struct.pack(">H", len(p))
        else:
            hdr += bytes([0x80 | 127]) + struct.pack(">Q", len(p))
        self.s.sendall(hdr + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(p)))


def connect(event_subscriptions=0):
    ws = WS()
    hello = ws.recv()["d"]
    ident = {"rpcVersion": 1, "eventSubscriptions": event_subscriptions}
    auth = hello.get("authentication")
    if auth:
        with open(CONF) as f:
            pw = json.load(f).get("server_password", "")
        secret = base64.b64encode(hashlib.sha256((pw + auth["salt"]).encode()).digest()).decode()
        ident["authentication"] = base64.b64encode(hashlib.sha256((secret + auth["challenge"]).encode()).digest()).decode()
        del pw, secret
    ws.send({"op": 1, "d": ident})
    while True:
        m = ws.recv()
        if m["op"] == 2:
            return ws


def call(ws, rtype, data=None):
    ws.send({"op": 6, "d": {"requestType": rtype, "requestId": "r", "requestData": data or {}}})
    while True:
        m = ws.recv()
        if m["op"] == 7:
            st = m["d"]["requestStatus"]
            if not st.get("result"):
                raise SystemExit(f"{rtype} failed: {st.get('code')} {st.get('comment', '')}")
            return m["d"].get("responseData", {})


LIVE_SCENE, LIVE_INPUT, STILL_SCENE = "RatCam Live", "ratcam-live-media", "Scene"


def setup(ws, base):
    """Scene "RatCam Live" with a Media Source reading the renderer's raw MJPEG over loopback.

    (A Browser Source would be simpler, but on the target Mac OBS's CEF never loads a page.)
    ffmpeg's multipart demuxer stamps frames at 25 fps, so read raw JPEGs with an explicit
    framerate and no buffering, which keeps latency at about one frame.
    """
    scenes = [x["sceneName"] for x in call(ws, "GetSceneList")["scenes"]]
    if LIVE_SCENE not in scenes:
        call(ws, "CreateScene", {"sceneName": LIVE_SCENE})
    inputs = [x["inputName"] for x in call(ws, "GetInputList")["inputs"]]
    settings = {"is_local_file": False, "input": base.rstrip("/") + "/raw.mjpg", "input_format": "mjpeg",
                "ffmpeg_options": "framerate=30 fflags=nobuffer probesize=32768 analyzeduration=0",
                "buffering_mb": 0, "reconnect_delay_sec": 1, "close_when_inactive": False,
                "restart_on_activate": False, "hw_decode": False, "clear_on_media_end": False, "looping": False}
    if LIVE_INPUT in inputs:
        call(ws, "SetInputSettings", {"inputName": LIVE_INPUT, "inputSettings": settings})
        items = call(ws, "GetSceneItemList", {"sceneName": LIVE_SCENE})["sceneItems"]
        ids = [i["sceneItemId"] for i in items if i["sourceName"] == LIVE_INPUT]
        item = ids[0] if ids else call(ws, "CreateSceneItem", {"sceneName": LIVE_SCENE, "sourceName": LIVE_INPUT})["sceneItemId"]
    else:
        item = call(ws, "CreateInput", {"sceneName": LIVE_SCENE, "inputName": LIVE_INPUT, "inputKind": "ffmpeg_source",
                                        "inputSettings": settings, "sceneItemEnabled": True})["sceneItemId"]
    v = call(ws, "GetVideoSettings")
    call(ws, "SetSceneItemTransform", {"sceneName": LIVE_SCENE, "sceneItemId": item, "sceneItemTransform": {
        "positionX": 0, "positionY": 0, "boundsType": "OBS_BOUNDS_SCALE_INNER",
        "boundsWidth": v["baseWidth"], "boundsHeight": v["baseHeight"], "boundsAlignment": 0, "alignment": 5}})
    return {"scene": LIVE_SCENE, "input": LIVE_INPUT, "sceneItemId": item, "input_url": settings["input"]}


def main(a):
    import atexit
    ws = connect()
    atexit.register(ws.close)
    if a[0] == "call":
        print(json.dumps(call(ws, a[1], json.loads(a[2]) if len(a) > 2 else None), indent=1))
    elif a[0] == "shot":
        d = {"sourceName": a[1], "imageFormat": "png"}
        if len(a) > 3:
            d["imageWidth"] = int(a[3])
        img = call(ws, "GetSourceScreenshot", d)["imageData"]
        with open(a[2], "wb") as f:
            f.write(base64.b64decode(img.split(",", 1)[1]))
        print(a[2])
    elif a[0] == "setup":
        print(json.dumps(setup(ws, a[1] if len(a) > 1 else "http://127.0.0.1:8787/")))
    elif a[0] in ("live", "still"):
        call(ws, "SetCurrentProgramScene", {"sceneName": LIVE_SCENE if a[0] == "live" else STILL_SCENE})
        print(json.dumps({"program": call(ws, "GetCurrentProgramScene")["sceneName"]}))
    elif a[0] == "still-if-live":
        if call(ws, "GetCurrentProgramScene")["sceneName"] == LIVE_SCENE:
            call(ws, "SetCurrentProgramScene", {"sceneName": STILL_SCENE})
        print(json.dumps({"program": call(ws, "GetCurrentProgramScene")["sceneName"]}))
    elif a[0] == "remove":
        if call(ws, "GetCurrentProgramScene")["sceneName"] == LIVE_SCENE:
            call(ws, "SetCurrentProgramScene", {"sceneName": STILL_SCENE})
        call(ws, "RemoveScene", {"sceneName": LIVE_SCENE})
        if LIVE_INPUT in [x["inputName"] for x in call(ws, "GetInputList")["inputs"]]:
            call(ws, "RemoveInput", {"inputName": LIVE_INPUT})
        print(json.dumps({"removed": [LIVE_SCENE, LIVE_INPUT]}))


if __name__ == "__main__":
    main(sys.argv[1:])
