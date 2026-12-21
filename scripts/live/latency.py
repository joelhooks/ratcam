# Measure command-to-OBS latency: flip the live background colour and poll OBS's source screenshot.
import base64, json, os, socket, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import obsws
sp = os.path.join(os.environ.get("TMPDIR", "/tmp"), "ratcam", "td.sock")
def rat(method, params):
    s = socket.socket(socket.AF_UNIX); s.connect(sp)
    s.sendall((json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}) + "\n").encode())
    s.recv(65536); s.close()
ws = obsws.connect()
def px():
    d = obsws.call(ws, "GetSourceScreenshot", {"sourceName": "ratcam-live-media", "imageFormat": "bmp", "imageWidth": 32, "imageHeight": 18})["imageData"]
    b = base64.b64decode(d.split(",", 1)[1]); off = int.from_bytes(b[10:14], "little"); bpp = int.from_bytes(b[28:30], "little") // 8
    h = int.from_bytes(b[22:26], "little", signed=True); w = int.from_bytes(b[18:22], "little")
    row = (w * bpp + 3) & ~3
    i = off + (abs(h) - 1 if h > 0 else 0) * row  # top row
    return b[i + 2], b[i + 1], b[i]  # r,g,b
res = []
for trial in range(5):
    for color, test in (([1, 0, 0], lambda c: c[0] > 200 and c[1] < 60), ([0, 0, 1], lambda c: c[2] > 200 and c[0] < 60)):
        t0 = time.perf_counter(); rat("live.set", {"bg": color})
        while not test(px()):
            if time.perf_counter() - t0 > 5: break
        res.append(round((time.perf_counter() - t0) * 1000))
    time.sleep(0.3)
rat("live.set", {"chroma": False})
t0 = time.perf_counter(); px(); shot = round((time.perf_counter() - t0) * 1000)
print(json.dumps({"latency_ms": res, "screenshot_call_ms": shot}))
ws.close()
