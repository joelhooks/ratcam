#!/usr/bin/env python3
"""Lip-sync tap: OBS audio meter -> `live.voice` on the ratcam control socket.

OBS already meters every audio input it captures. This subscribes to obs-websocket's
InputVolumeMeters event (about 20 Hz) for one input (default "Mic/Aux"), turns the first
channel's RMS into dBFS and sends it to `ratcam live` as {"method":"live.voice","params":{"db":..}}.
No audio is opened here, so no microphone permission is involved. Read-only on OBS.

  voice_tap.py [--input "Mic/Aux"] [--socket PATH]
"""
import json, math, os, socket, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import obsws  # noqa: E402

INPUT_VOLUME_METERS = 1 << 16


def sock_path(argv):
    if "--socket" in argv:
        return argv[argv.index("--socket") + 1]
    if os.environ.get("RATCAM_SOCKET"):
        return os.environ["RATCAM_SOCKET"]
    if os.environ.get("XDG_RUNTIME_DIR"):
        return os.path.join(os.environ["XDG_RUNTIME_DIR"], "ratcam", "td.sock")
    return os.path.join(os.environ.get("TMPDIR", "/tmp"), "ratcam", "td.sock")


class Rat:
    def __init__(self, path):
        self.path, self.s, self.n = path, None, 0

    def send(self, db, method="live.voice"):
        try:
            if self.s is None:
                self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.s.connect(self.path)
                self.s.setblocking(False)
            self.n += 1
            msg = {"jsonrpc": "2.0", "id": self.n, "method": method, "params": {"db": round(db, 1)}}
            self.s.sendall((json.dumps(msg) + "\n").encode())
            try:  # drain replies without waiting for them
                while self.s.recv(65536):
                    pass
            except BlockingIOError:
                pass
        except OSError:
            if self.s:
                self.s.close()
            self.s = None


def main(argv):
    name = argv[argv.index("--input") + 1] if "--input" in argv else "Mic/Aux"
    caller = argv[argv.index("--caller") + 1] if "--caller" in argv else "Caller"
    # The server replies once per frame per connection. Never queue the
    # alternating meters behind each other on a single request stream.
    rat, listener = Rat(sock_path(argv)), Rat(sock_path(argv))
    while True:
        try:
            ws = obsws.connect(event_subscriptions=INPUT_VOLUME_METERS)
            while True:
                m = ws.recv()
                if m.get("op") != 5 or m["d"].get("eventType") != "InputVolumeMeters":
                    continue
                for inp in m["d"]["eventData"]["inputs"]:
                    source = inp.get("inputName")
                    if source not in (name, caller):
                        continue
                    lv = inp.get("inputLevelsMul") or []
                    mag = lv[0][0] if lv and lv[0] else 0.0
                    db = 20 * math.log10(mag) if mag > 1e-6 else -120.0
                    # Deliver the first silent sample too: otherwise the last
                    # open vowel can stick for ten meter ticks.
                    if source == name:
                        rat.send(db)
                    else:
                        listener.send(db, "live.listen")
        except (OSError, SystemExit) as e:
            print(f"voice_tap: {e}; retrying in 2 s", file=sys.stderr, flush=True)
            time.sleep(2)


if __name__ == "__main__":
    main(sys.argv[1:])
