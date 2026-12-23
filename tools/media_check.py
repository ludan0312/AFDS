"""Offline/local AFDS framed input -> in-memory FFmpeg verification, no media files."""
import argparse
import contextlib
import os
import shutil
import struct
import subprocess as sp
import threading
import time


def exact(src, size):
    data = bytearray()
    while len(data) < size:
        part = src.read(size-len(data))
        if not part:
            raise ValueError("incomplete transfer")
        data.extend(part)
    return data


def decode(src, mode):
    video = mode == "video"
    expected = 30 if mode == "batch" else 1
    if exact(src, 4) != b"AFB1":
        raise ValueError("missing header")
    start = time.monotonic()
    ffmpeg = shutil.which("ffmpeg")
    cmd = [ffmpeg, "-nostdin", "-hide_banner", "-v", "error", "-xerror",
           "-err_detect", "explode", "-threads", "2", "-probesize", "32768",
           "-analyzeduration", "100000", "-f", "h264" if video else "png_pipe",
           "-i", "pipe:0", "-map", "0:v:0", "-fps_mode", "passthrough",
           "-f", "framecrc", "pipe:1"]
    frames = 0
    first = None
    dimensions = None

    def drain():
        nonlocal first, frames, dimensions
        for row in proc.stdout:
            if row.startswith(b"#dimensions"):
                dimensions = row.split()[-1].decode("ascii")
            if row.startswith(b"0,"):
                if first is None:
                    first = time.monotonic()-start
                frames += 1

    total = items = part = 0
    tail = bytearray()
    env = {k:v for k,v in os.environ.items() if k.upper() != "FFREPORT"}
    with sp.Popen(cmd, stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.DEVNULL, env=env) as proc:
        thread = threading.Thread(target=drain)
        thread.start()
        try:
            while True:
                size = struct.unpack(">I", exact(src, 4))[0]
                if size == 0xffffffff:
                    if part or items != expected or src.read(1):
                        raise ValueError("invalid terminal")
                    break
                if size == 0:
                    if not part or (not video and tail != b"\0\0\0\0IEND\xaeB`\x82"):
                        raise ValueError("invalid end of item")
                    items += 1
                    part = 0
                    tail.clear()
                    continue
                if size > 65543 or items >= expected or part+size > (96 if video else 24)<<20:
                    raise ValueError("excess data")
                data = exact(src, size)
                if not part and not video and not data.startswith(b"\x89PNG\r\n\x1a\n"):
                    raise ValueError("invalid PNG")
                tail = (tail+data)[-12:]
                part += size
                total += size
                proc.stdin.write(data)
            proc.stdin.close()
            rc = proc.wait(timeout=8)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            # Windows may fail to flush buffered bytes to an aborted decoder.
            # Close here so Popen.__exit__ preserves the original framing error.
            with contextlib.suppress(OSError):
                proc.stdin.close()
            thread.join()
    elapsed = time.monotonic()-start
    if rc or not frames or not dimensions or (not video and frames != expected):
        raise ValueError("decode failed or unexpected count")
    return dict(mode=mode, items=items, frames=frames, dimensions=dimensions,
                seconds=round(elapsed,3), first_decoded_ms=round(first*1000,1),
                bytes=total, fps=round(frames/elapsed,2), kbps=round(total*.008/elapsed,1))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Only use after explicit device capture permission")
    parser.add_argument("transport", type=int)
    parser.add_argument("mode", choices=["png","batch","video"])
    args = parser.parse_args()
    command = "su -c 'umask 077; ulimit -c 0 && /data/adb/modules/afds/bin/afds-agent receive-"+args.mode+"'"
    print("Waiting for local approval", flush=True)
    with sp.Popen(["adb","-t",str(args.transport),"exec-out",command],
                  stdout=sp.PIPE, stderr=sp.DEVNULL) as cli:
        timer = threading.Timer(140, cli.kill)
        timer.start()
        try:
            try:
                result = decode(cli.stdout, args.mode)
            except ValueError as error:
                raise SystemExit(f"Rejected: {error}") from None
            except (OSError, sp.TimeoutExpired):
                raise SystemExit("Rejected: decoder I/O failure") from None
            if cli.wait(timeout=5):
                raise SystemExit("receiver failed")
            print(result)
        finally:
            timer.cancel()
            if cli.poll() is None:
                cli.kill()
