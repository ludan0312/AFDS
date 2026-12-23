"""Read-only AFDS control acceptance. Never sends heartbeats or input."""
import argparse
import subprocess
import time

def observe(transport):
    cmd = ["adb","-t",str(transport),"shell","-T",
           "su -c 'getprop ro.product.device; getenforce; read t rest </proc/uptime; echo $t; /data/adb/modules/afds/bin/afds-agent ui-report'"]
    last = -1
    active = False
    start = time.monotonic()
    while time.monotonic()-start < 180:
        lines = subprocess.check_output(cmd,timeout=4).decode().split()
        if len(lines)!=4 or lines[:2]!=["myron","Enforcing"]:
            raise RuntimeError("unexpected device status")
        phase, n = lines[3].rsplit("-",1)
        n = int(n)
        if not last <= n <= 60 or phase not in ("ui-pending","ui-active","idle"):
            raise RuntimeError("unexpected progress")
        if n!=last or phase=="idle" and active:
            print(lines[2],phase,n,flush=True)
        active = active or phase=="ui-active"
        if phase=="idle" and (active or n):
            if n!=60 or not active:
                raise RuntimeError("incomplete or unobserved run")
            return
        last=n
        time.sleep(.35)
    raise TimeoutError("incomplete run")


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("transport",type=int)
    observe(parser.parse_args().transport)
