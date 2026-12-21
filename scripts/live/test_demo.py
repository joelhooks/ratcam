"""Run with uv run --with numpy python scripts/live/test_demo.py."""
import json
from pathlib import Path
import tempfile
import unittest
import wave

import numpy as np

import demo


class DemoTests(unittest.TestCase):
    def test_caller_never_drives_speech_and_no_future_samples(self):
        caller = np.full(5 * demo.STEP, .5)
        rat = np.zeros_like(caller)
        rat[2 * demo.STEP:] = np.sin(2 * np.pi * 500 * np.arange(3 * demo.STEP) / demo.RATE) * .2
        take = demo.take(rat, caller)
        self.assertEqual(take['levels'][:3], [[-120., -120.], [-120., -120.], [-120., -6.]])
        self.assertEqual(take['bands'][:3], [[0.] * 6] * 3)
        self.assertGreater(take['bands'][3][1], .99)
        self.assertGreater(take['levels'][3][0], -20)

    def test_mix_uses_absolute_offsets_gain_and_frame_aligned_end(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with wave.open(str(root / 'line.wav'), 'wb') as wav:
                wav.setparams((1, 2, 48000, 0, 'NONE', 'none'))
                wav.writeframes(np.full(4800, 16384, dtype='<i2').tobytes())
            script = root / 'script.json'
            cues = {'lines': [{'speaker': 'rat', 'wav': 'line.wav', 'start_ms': 50},
                              {'speaker': 'caller', 'wav': 'line.wav', 'start_ms': 0}],
                    'gain_db': {'caller': -6}, 'end_ms': 151}
            script.write_text(json.dumps(cues))
            rat, caller = demo.mix(script)
            self.assertEqual(len(rat), 5 * demo.STEP)
            self.assertEqual(np.flatnonzero(rat)[0], 2400)
            self.assertAlmostEqual(caller[0], .5 * 10**(-.3))
            self.assertEqual(demo.prepare(script, root / 'out'), 5)
            with self.assertRaises(FileExistsError):
                demo.prepare(script, root / 'out')
            for invalid in (149, 30000):
                script.write_text(json.dumps(dict(cues, end_ms=invalid)))
                with self.assertRaises(ValueError):
                    demo.mix(script)


if __name__ == '__main__':
    unittest.main()
