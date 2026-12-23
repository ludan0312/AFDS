"""Local-only, with WSL synthetic sources and private temporary FIFO."""
import os
import resource
import shutil
import subprocess as sp
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"tools"))
from media_check import decode

assert __debug__ and os.getuid()==0
os.umask(0o077)
os.environ["OPENBLAS_NUM_THREADS"]="1"


def command(op, success=True):
    p=sp.run([agent,op],capture_output=True,timeout=3)
    assert (p.returncode==0)==success,op
    return p.stdout.strip().decode()


def script(name, body):
    path=module/name
    path.write_text("#!/bin/sh\n"+body+"\n")
    path.chmod(0o700)


def launch():
    proc=sp.Popen([agent,"serve"],stdout=sp.DEVNULL)
    for _ in range(100):
        if sock.is_socket() and proc.poll() is None:
            time.sleep(.06)
            if command("status")=="idle":
                return proc
        time.sleep(.02)
    raise RuntimeError("no agent")


def request(mode):
    assert command("visible")=="idle"
    p=sp.Popen([agent,"receive-"+mode],stdout=sp.PIPE,stderr=sp.DEVNULL)
    for _ in range(20):
        text=command("visible")
        if text.startswith("ask-"+mode+":"):
            return p, text.split(":")[1]
        time.sleep(.05)
    raise RuntimeError("no prompt")


def metrics(mode):
    p,token=request(mode)
    assert command("status")=="ask-"+mode
    command("approve",False)
    command("receive-video",False)
    assert not fifo.exists()
    stop=threading.Event()
    peaks=[]
    def heartbeat():
        while not stop.wait(.55):
            command("visible")
            mem=Path(f"/proc/{server.pid}/status").read_text()
            peaks.append(int(mem.split("VmRSS:")[1].split()[0]))
    thread=threading.Thread(target=heartbeat)
    before=resource.getrusage(resource.RUSAGE_CHILDREN)
    thread.start()
    try:
        assert command("allow-"+token) in ("capturing","recording")
        value=decode(p.stdout,mode)
        assert p.wait(timeout=2)==0
    finally:
        stop.set()
        thread.join()
    after=resource.getrusage(resource.RUSAGE_CHILDREN)
    print(value, "agent_sample_peak_KiB",max(peaks,default=0),
          "reaped_children_cpu_s",round(after.ru_utime+after.ru_stime-before.ru_utime-before.ru_stime,3),flush=True)
    assert command("status")=="idle" and not fifo.exists()
    if mode=="video":
        assert value["frames"]==900 and value["seconds"]>=59


with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    root=Path(tmp)
    os.environ["AFDS_TEST_ROOT"]=tmp
    module=root/"module"
    module.mkdir()
    agent=module/"afds-agent"
    shutil.copyfile("target/x86_64-unknown-linux-musl/release/afds-agent",agent)
    agent.chmod(0o700)
    runtime=root/"afds/runtime"
    sock=runtime/"control.sock"
    fifo=runtime/"video.fifo"
    script("screencap",'[ "$1" = -p ] || exit 9\nexec /usr/bin/ffmpeg -v error -f lavfi -i testsrc2=s=600x1304 -frames:v 1 -threads 1 -f image2pipe -vcodec png -')
    script("screenrecord",'''[ "$1" = --output-format=h264 ] && [ "$7" = 60 ] && [ -p "$8" ] || exit 9
echo vendor-noise
exec /usr/bin/ffmpeg -y -v error -re -f lavfi -i testsrc2=s=600x1304:r=15 -frames:v 900 -c:v libx264 -threads 2 -preset ultrafast -tune zerolatency -g 30 -b:v 4M -f h264 "$8"''')
    server=launch()
    try:
        command("receive-png",False)
        if "--full" in sys.argv:
            metrics("png")
            metrics("batch")
            for _ in range(3):
                metrics("video")
        else:
            metrics("png")
    finally:
        if server.poll() is None:
            command("stop")
        server.wait(timeout=3)
    assert not fifo.exists()
    if "--faults" in sys.argv:
        for reason in ("stop","lost-heartbeat","disconnect","blocked","wrong-id","crash"):
            server=launch()
            p,token=request("video")
            if reason=="wrong-id":
                command("allow-"+("0" if token[0]!="0" else "1")+token[1:],False)
                assert p.wait(timeout=2)!=0 and p.stdout.read()==b""
            else:
                command("allow-"+token)
                assert p.stdout.read(4)==b"AFB1"
                time.sleep(.3)
                assert fifo.is_fifo() and fifo.stat().st_mode & 0o777==0o600
                if reason=="stop":
                    assert command("stop")=="stopped"
                elif reason=="disconnect":
                    p.kill()
                elif reason=="crash":
                    server.kill()
                elif reason=="lost-heartbeat":
                    # Keep consuming, so only the foreground lease can expire.
                    t=time.monotonic()
                    p.communicate(timeout=6)
                    assert 3 < time.monotonic()-t < 5
                elif reason=="blocked":
                    assert server.wait(timeout=3)!=0
            server.wait(timeout=3)
            p.communicate(timeout=3)
            if reason=="crash":
                server=launch()
                command("stop")
                server.wait(timeout=2)
            assert not fifo.exists() and not sock.exists()
            assert sorted(x.name for x in runtime.iterdir())==["agent.lock"]
            print("PASS",reason,flush=True)
