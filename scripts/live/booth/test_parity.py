"""Compare the in-process guard against a built free-hide-v2 recorder."""
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile

from guard import Booth


def sessions():
    # m/w/c are cuts, s/h are graphic show/hide, p is a push.
    yield [(14, 's'), (58, 'h'), (59, 'h'), (59, 'p'), (58, 'p'), (88, 'p'), (89, 'p')]
    yield [(i * 60, 'wm'[1 - i % 2]) for i in range(7)] + [(420, 's'), (465, 'h'), (495, 'p')]
    for shot, due in ('m', 360), ('c', 240):
        for cue in 'ps':
            yield [(0, shot), (due, cue), (due + 29, cue), (due + 30, cue)]
    # The setup shot is still up for a late punchline, and a push still leaves at 240.
    yield [(0, 'm'), (319, 'p'), (558, 'w'), (559, 'w')]
    yield [(0, 'm'), (340, 's'), (385, 'h'), (415, 'p'), (444, 'p'), (445, 'p')]
    yield [(0, 's'), (180, 'h'), (209, 'm'), (210, 'm')]
    yield [(0, 'h'), (1, 'w')]
    rng = random.Random(19)
    for _ in range(30):
        rows = []
        frame = 0
        for _ in range(24):
            rows.append((frame, rng.choice('wmcshp')))
            frame += rng.choice([1, 59, 60, 61, 90, 180, 210, 240, 360])
        yield rows


def check(exe, root):
    guards = json.loads(subprocess.check_output([exe, 'booth', 'tools']))['guards']
    assert guards['version'] == 'free-hide-v2'
    cues = {k: {'tool': 'camera_cut', 'name': v} for k, v in zip('wmc', ['wide', 'medium', 'close'])}
    cues.update(s={'tool': 'graphic_show', 'id': 'bargain_bin'},
                h={'tool': 'graphic_hide'}, p={'tool': 'camera_push_in'})
    count = 0
    for index, rows in enumerate(sessions()):
        journal = root / f'{index}.json'
        beats = [{'frame': f, 'cue': cues[key]} for f, key in rows]
        result = subprocess.run([exe, 'booth', 'record', '--frames', str(rows[-1][0]+1),
                                 '--out', str(journal)], check=True, capture_output=True,
                                text=True, input=''.join(json.dumps(b)+'\n' for b in beats))
        now = 0
        booth = Booth(root / 'calls.db', lambda: now)
        call = f'{index:016d}'
        accepted = []
        try:
            assert booth.start(call)
            for beat, line in zip(beats, result.stdout.splitlines(), strict=True):
                now = beat['frame'] / 30
                assert booth.heartbeat(call)
                args = beat['cue'].copy()
                answer = booth.submit(call, args.pop('tool'), args)
                assert answer['accepted'] == json.loads(line)['accepted'], (index, beat, answer, line)
                count += 1
                if answer['accepted']:
                    accepted.append(beat)
                    assert booth.outbox.get_nowait().cue == beat['cue']
                    booth.outbox.task_done()
            if accepted:
                assert json.loads(journal.read_text())['events'] == accepted
            else:
                assert not journal.exists()
        finally:
            booth.db.close()
    print(f'{count} guard decisions and {index + 1} journal outcomes matched')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as tmp:
        check(sys.argv[1], Path(tmp))
