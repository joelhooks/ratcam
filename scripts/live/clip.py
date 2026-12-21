# Record a short clip of the OBS scene via GetSourceScreenshot (OBS's own pixels), while
# feeding the jaw a speech-like level and changing expression once. Writes frames + times.
import base64, json, math, os, socket, sys, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import obsws
out = sys.argv[1]; dur = float(sys.argv[2]) if len(sys.argv) > 2 else 12
os.makedirs(out, exist_ok=True)
sp = os.path.join(os.environ.get("TMPDIR", "/tmp"), "ratcam", "td.sock")
s = socket.socket(socket.AF_UNIX); s.connect(sp); rid = [0]
def rat(m, p):
    rid[0] += 1
    s.sendall((json.dumps({"jsonrpc": "2.0", "id": rid[0], "method": m, "params": p}) + "\n").encode()); s.recv(65536)
t0 = time.perf_counter()
def driver():
    did = set()
    while (t := time.perf_counter() - t0) < dur:
        if 2.0 < t < 5.5 or 7.5 < t < 10.5:  # two "sentences": ~4 Hz syllables
            env = max(0.0, math.sin(t * 2 * math.pi * 4.2)) ** 0.6 * (0.7 + 0.3 * math.sin(t * 1.7))
            rat("live.voice", {"db": -50 + 40 * env})
        if t > 6.0 and "expr" not in did:
            rat("expression.apply", {"preset": "happy-bruxing"}); did.add("expr")
        if t > 9.0 and "back" not in did:
            rat("expression.apply", {"preset": "neutral"}); did.add("back")
        time.sleep(1 / 40)
threading.Thread(target=driver, daemon=True).start()
ws = obsws.connect(); times = []; i = 0
while (t := time.perf_counter() - t0) < dur:
    d = obsws.call(ws, "GetSourceScreenshot", {"sourceName": "RatCam Live", "imageFormat": "jpg", "imageWidth": 1280, "imageHeight": 720, "imageCompressionQuality": 90})["imageData"]
    open(f"{out}/f{i:04d}.jpg", "wb").write(base64.b64decode(d.split(",", 1)[1])); times.append(t); i += 1
    nxt = t0 + i / 30
    if nxt > time.perf_counter(): time.sleep(nxt - time.perf_counter())
json.dump(times, open(f"{out}/times.json", "w"))
rat("expression.apply", {"preset": "neutral"})
print(json.dumps({"frames": i, "fps": round(i / dur, 1)}))
ws.close()
