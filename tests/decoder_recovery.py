"""Synthetic only. Two orientations, independent GOP recovery, no capture files."""
import io
import os
import re
import struct
import subprocess as sp
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from media_check import decode


def framed(data):
    result = bytearray(b"AFB1")
    for pos in range(0, len(data), 65536):
        block = data[pos:pos+65536]
        result.extend(struct.pack(">I", len(block)))
        result.extend(block)
    return io.BytesIO(result + b"\0" * 4 + b"\xff" * 4)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("requires assertions")
    os.environ.pop("FFREPORT", None)
    for size in ("320x640", "640x320"):
        stream = sp.check_output([
            "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
            "testsrc2=size=" + size + ":rate=15", "-frames:v", "30",
            "-c:v", "libx264", "-threads", "2", "-g", "15", "-bf", "0",
            "-x264-params", "repeat-headers=1:scenecut=0", "-f", "h264", "pipe:1"
        ])
        sps = [m.start() for m in re.finditer(b"\\x00\\x00\\x00\\x01\\x67", stream)]
        assert len(sps) == 2
        for start, expected in zip(sps, (30, 15)):
            stats = decode(framed(stream[start:]), "video")
            assert stats["dimensions"] == size and stats["frames"] == expected, stats
        print(size, "full and second GOP decode PASS")
