"""Linux-only local simulation using an ephemeral artificial module tree."""
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile
import time

os.umask(0o077)
assert os.getuid() == 0 and __debug__
for script in Path("android-module").glob("*.sh"):
    sp.run(["sh", "-n", script], check=True)


def call(op, ok=True):
    r = sp.run([agent, op], capture_output=True, text=True, timeout=2)
    assert (r.returncode == 0) == ok, (op, r)
    return r.stdout.strip()


def launch():
    p = sp.Popen([agent, "serve"], stdout=sp.DEVNULL)
    for _ in range(100):
        if p.poll() is not None:
            raise RuntimeError("early exit")
        if sock.exists():
            time.sleep(.05)
            assert call("status") == "idle"
            return p
        time.sleep(.02)
    raise TimeoutError()


with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    root = Path(tmp)
    os.environ["AFDS_TEST_ROOT"] = tmp
    module = root/"module"
    module.mkdir()
    agent = module/"bin/afds-agent"
    agent.parent.mkdir()
    shutil.copyfile("target/x86_64-unknown-linux-musl/release/afds-agent", agent)
    agent.chmod(0o700)
    for name in ("action.sh", "service.sh", "uninstall.sh"):
        shutil.copyfile(Path("android-module")/name, module/name)
    private = root/"afds"
    runtime = private/"runtime"
    sock = runtime/"control.sock"
    delays = []
    for i in range(10):
        p = launch()
        assert all(x.stat().st_mode & 0o777 == mode for x,mode in (
            (private,0o700),(runtime,0o700),(sock,0o600),(runtime/"agent.lock",0o600)))
        call("serve", False)
        call("approve", False)
        call("arbitrary", False)
        assert call("request") == "pending"
        assert call("approve") == "authorized"
        assert call("visible") == "authorized"
        start = time.monotonic()
        if i%2:
            sp.run(["sh", module/"action.sh"], check=True, stdout=sp.PIPE, timeout=2)
        else:
            assert call("stop") == "stopped"
        assert p.wait(timeout=2) == 0 and not sock.exists()
        delays.append(time.monotonic()-start)
        assert call("stop") == "stopped"
        call("approve", False)
    print("10 cycles PASS, max stop ms", round(max(delays)*1000))
    for marker in ("disable", "remove"):
        p = launch()
        call("request")
        call("approve")
        (module/marker).touch()
        assert p.wait(timeout=2)==0 and not sock.exists()
        call("serve",False)
        (module/marker).unlink()
    p = launch()
    call("request")
    call("approve")
    p.kill()
    p.wait()
    p = launch()
    call("request")
    call("approve")
    assert p.wait(timeout=6)==0 and not sock.exists()
    private.chmod(0o755)
    call("serve", False)
    private.chmod(0o700)
    os.chown(private,1000,1000)
    call("serve",False)
    os.chown(private,0,0)
    sock.symlink_to(module)
    call("serve",False)
    assert sock.is_symlink()
    sock.unlink()
    print("markers, crash recovery, lease expiry, unsafe storage PASS")
    for _ in range(3):
        sp.run(["sh",module/"service.sh"],check=True)
        for _ in range(100):
            if sock.exists():
                break
            time.sleep(.02)
        assert call("status")=="idle"
        call("request")
        call("approve")
        sp.run(["sh",module/"uninstall.sh"],check=True,stdout=sp.PIPE,timeout=2)
        assert not private.exists()
    print("3 service/uninstall script cycles PASS")
    p = launch()
    call("request")
    call("approve")
    start = time.monotonic()
    while time.monotonic() - start < 29:
        assert call("visible") == "authorized"
        time.sleep(1)
    assert p.wait(timeout=3)==0 and not sock.exists()
    duration = time.monotonic() - start
    assert 29.9 <= duration <= 32
    print("hard expiry PASS", round(duration, 2))
