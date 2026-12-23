"""Linux-only guarded AFDS pad test. Commands terminate at a synthetic recorder."""
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile
import time

assert __debug__ and os.getuid() == 0
os.umask(0o077)
display="""Display: mDisplayId=0 (organized)
init=1200x2608 480dpi cur=1200x2608
mCurrentFocus=Window{123 u0 com.sukisu.ultra/com.sukisu.ultra.ui.webui.TestActivity}
mRotation=0 mDeferredRotationPauseCount=0
"""


def call(command, success=True):
    p = sp.run([agent, command], capture_output=True, text=True, timeout=4)
    assert (p.returncode == 0) == success, command[:8]
    return p.stdout.strip()


def boot():
    fixture.write_text(display)
    p = sp.Popen([agent,"serve"],stdout=sp.DEVNULL)
    for _ in range(80):
        if sock.is_socket():
            time.sleep(.05)
            assert call("status") == "idle"
            return p
        time.sleep(.025)
    raise TimeoutError()


def pending():
    assert call("visible") == "idle"
    ticket = call("ui-begin")
    assert ticket.startswith("ready-")
    return ticket[6:]


def start():
    ident = pending()
    call("receive-png",False)
    call("request",False)
    return call("ui-allow-"+ident)


def shutdown(p):
    if p.poll() is None:
        call("stop")
    p.wait(timeout=2)
    assert not sock.exists()


def events():
    return log.read_text().splitlines() if log.exists() else []


with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    os.environ["AFDS_TEST_ROOT"] = tmp
    folder = Path(tmp)/"module"
    folder.mkdir()
    sock = Path(tmp)/"afds/runtime/control.sock"
    fixture = folder/"display.fixture"
    log = folder/"synthetic-events"
    agent = folder/"afds-agent"
    shutil.copyfile("target/x86_64-unknown-linux-musl/release/afds-agent",agent)
    agent.chmod(0o700)
    fake = folder/"input.fixture"
    fake.write_text('#!/bin/sh\necho "$@" >> "$AFDS_TEST_ROOT/module/synthetic-events"\n')
    fake.chmod(0o700)
    p = boot()
    call("ui-begin",False)
    call("visible")
    call("ui-do-"+"0"*32+"-0-tap",False)
    call("ui-allow-"+"0"*32,False)
    call("ui-do-x;id",False)
    call("ui-do-99999-99999",False)
    assert not events()
    step = start()
    for i in range(60):
        if i%5==0:
            assert call("visible")=="ui-active"
        assert call("ui-do-"+step)=="sent"
        for _ in range(15):
            nxt = call("ui-ack-"+step)
            if nxt!="busy":
                break
        assert nxt!="busy" and step!=nxt
        step=nxt
    assert step=="complete" and call("ui-report")=="idle-60"
    assert events()==["tap 600 1304"]*20+["swipe 420 1304 780 1304 220"]*20+["keyevent 22","keyevent 21"]*10
    shutdown(p)
    print("60 fixed actions and unapproved rejection PASS",flush=True)

    for name in ("preapproval","wrong-id","scope","bounds","rotation","focus","dimensions","multidisplay","expiry","replay","no-effect","stop"):
        p=boot()
        before=len(events())
        if name=="preapproval":
            call("ui-do-"+pending()+"-0-tap",False)
        else:
            step=start()
            if name=="scope":
                step=step.replace("tap","left")
            if name=="wrong-id":
                step=("0" if step[0]!="0" else "1")+step[1:]
            if name=="bounds":
                step+="-10000-9000"
            if name=="rotation":
                fixture.write_text(display.replace("mRotation=0","mRotation=1"))
            if name=="focus":
                fixture.write_text(display.replace("123","999"))
            if name=="dimensions":
                fixture.write_text(display.replace("cur=1200","cur=1160"))
            if name=="multidisplay":
                fixture.write_text(display+"Display: mDisplayId=1\n")
            if name=="expiry":
                time.sleep(2.2)
            if name=="stop":
                call("stop")
                p.wait(timeout=2)
            if name in ("replay","no-effect"):
                assert call("ui-do-"+step)=="sent"
                time.sleep(.08)
                if name=="replay":
                    call("ui-do-"+step,False)
                else:
                    assert call("ui-report")=="ui-active-0"
                    time.sleep(3.1)
            else:
                call("ui-do-"+step,False)
        p.wait(timeout=2)
        assert len(events())-before==int(name in ("replay","no-effect")),name
        print(name,"PASS",flush=True)
