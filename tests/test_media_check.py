import io
import shutil
import struct
import unittest
from tools.media_check import decode, exact


class Validation(unittest.TestCase):
    def test_short_read(self):
        with self.assertRaises(ValueError):
            exact(io.BytesIO(b"abc"), 4)

    def test_non_media(self):
        with self.assertRaises(ValueError):
            decode(io.BytesIO(b"vendor log"), "video")

    def test_corrupt_framing(self):
        if not shutil.which("ffmpeg"):
            self.skipTest("FFmpeg unavailable")
        for payload in [b"", struct.pack(">I",65544), b"\xff"*4,
                        struct.pack(">I",4)+b"bad!", b"\0"*4]:
            with self.subTest(payload=payload), self.assertRaises(ValueError):
                decode(io.BytesIO(b"AFB1"+payload), "png")

    @unittest.skipUnless(shutil.which("ffmpeg"), "FFmpeg unavailable")
    def test_early_stop_preserves_truncation_error(self):
        partial = b"\0\0\0\1\x67" + bytes(900)
        stream = b"AFB1" + struct.pack(">I",len(partial)) + partial
        with self.assertRaisesRegex(ValueError, "incomplete transfer"):
            decode(io.BytesIO(stream), "video")
