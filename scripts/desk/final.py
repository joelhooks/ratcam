"""Lay the finished cards on the finished shot, add the sound and check the file."""
import json
import subprocess
from contextlib import suppress

import numpy as np
from PIL import Image

from common import Refused
from preview import FPS, TILE, clashes

SLIDE = 8       # frames the first card takes to arrive


class Card:
    """An overlay, cut down to the part that isn't clear."""

    def __init__(self, rgba, enters_from):
        seen = rgba[..., 3] > 0
        rows, columns = np.flatnonzero(seen.any(1)), np.flatnonzero(seen.any(0))
        if not len(rows):
            raise Refused('a card is empty; make it again')
        self.y, self.x = rows[0], columns[0]
        part = rgba[self.y:rows[-1] + 1, self.x:columns[-1] + 1].astype(np.float32)
        alpha = part[..., 3:] / 255
        self.keep, self.add, self.travel = 1 - alpha, part[..., :3] * alpha + .5, enters_from

    def lay(self, frame, since):
        """`since` is the frame count since it started to slide in, or None once it is still."""
        x = self.x
        if since is not None and since < SLIDE:
            x += int(self.travel * (1 - (since + 1) / SLIDE) ** 3)
        wide = max(0, min(self.keep.shape[1], frame.shape[1] - x))
        spot = frame[self.y:self.y + len(self.keep), x:x + wide]
        spot[:] = np.clip(spot * self.keep[:, :wide] + self.add[:, :wide], 0, 255).astype(np.uint8)


def clash(show, moves):
    """The first frame where a card is up and the camera has left the desk shot."""
    return next(iter(clashes(show, moves)), None)


def assemble(shot, sound, out, log, frames, size, show, cards, wanted):
    """Write the film. Returns the frames in `wanted`, small, for the check sheet."""
    w, h = size
    tiles = {}
    with open(log, 'wb') as err:
        # The replay writes each JPEG full range in BT.601. The film is BT.709, and says so.
        src = subprocess.Popen(['ffmpeg', '-nostdin', '-v', 'error', '-i', str(shot), '-vf', f'scale={w}:{h}:flags=lanczos+accurate_rnd+full_chroma_int',
                                '-fps_mode', 'passthrough', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'], stdout=subprocess.PIPE, stderr=err)
        dst = subprocess.Popen(['ffmpeg', '-nostdin', '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', f'{w}x{h}', '-framerate', str(FPS), '-i', '-',
                                '-i', str(sound), '-map', '0:v', '-map', '1:a', '-vf', 'scale=out_color_matrix=bt709:out_range=tv,format=yuv420p',
                                '-colorspace', 'bt709', '-color_primaries', 'bt709', '-color_trc', 'bt709', '-c:v', 'libx264', '-preset', 'slow', '-crf', '18',
                                '-g', str(FPS * 2), '-c:a', 'aac', '-b:a', '192k', '-movflags', '+faststart', '-f', 'mp4', str(out)],
                               stdin=subprocess.PIPE, stderr=err)
        n, codes = 0, None
        try:
            while data := src.stdout.read(w * h * 3):
                if len(data) < w * h * 3 or n == frames:
                    raise Refused(f'the shot does not have exactly {frames} frames; call desk_render again')
                frame = np.frombuffer(bytearray(data), np.uint8).reshape(h, w, 3)
                for name, first, last, how in show:
                    if first <= n <= last:
                        cards[name].lay(frame, n - first if how == 'slide' else None)
                if n in wanted:
                    tiles[n] = Image.fromarray(frame).resize(TILE, Image.LANCZOS)
                dst.stdin.write(frame.data)
                n += 1
            dst.stdin.close()
            codes = src.wait(60), dst.wait(600)
        except BrokenPipeError:
            pass
        finally:
            for p in (src, dst):
                p.kill()
                p.wait()
            src.stdout.close()
            with suppress(BrokenPipeError):
                dst.stdin.close()
    # The encoder first: if it died, the frame count is short because of it, and a new shot would not help.
    if codes is None or codes[1]:
        raise RuntimeError(f'ffmpeg stopped while writing the film. The shot is fine; see {log.name}, and check there is room on the disk')
    if n != frames or codes[0]:
        raise Refused(f'the shot gave {n} readable frames, not {frames}; call desk_render again')
    return tiles


def inspect(path, log, frames, size):
    """Refuse a file that isn't the film we meant, or that doesn't play to its end."""
    info = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-count_frames', '-show_streams', '-of', 'json', str(path)], timeout=600))['streams']
    video, audio = [next(s for s in info if s['codec_type'] == kind) for kind in ('video', 'audio')]
    got = video['codec_name'], video['width'], video['height'], video['avg_frame_rate'], int(video['nb_read_frames']), audio['codec_name']
    want = 'h264', *size, f'{FPS}/1', frames, 'aac'
    drift = abs(float(audio['duration']) - float(video['duration']))
    if got != want or drift > 1 / FPS:
        raise RuntimeError(f'the film came out wrong: {got}, picture and sound {drift:.3f} s apart; wanted {want}')
    done = subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-xerror', '-i', str(path), '-f', 'null', '-'], capture_output=True, text=True, timeout=900)
    if done.returncode or done.stderr.strip():
        log.write_text(done.stderr)
        raise RuntimeError(f'the film does not play cleanly to the end; see {log.name}')
    return round(drift, 3)
