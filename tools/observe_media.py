"""Read-only P1-B process sampling, restricted to the AFDS daemon and its recorder."""
import argparse
import shlex
import subprocess
import time

QUERY = r"""read t rest </proc/uptime
echo "$t"
getenforce
/data/adb/modules/afds/bin/afds-agent status || exit 2
for p in $(pidof afds-agent); do
 if grep -aq serve /proc/$p/cmdline; then
  echo agent $p $(awk "{print \$14+\$15}" /proc/$p/stat) $(grep VmRSS /proc/$p/status | tr -dc 0-9)
  for c in $(pidof screenrecord); do
   if grep -q "^PPid:.*[[:space:]]$p$" /proc/$c/status 2>/dev/null; then
    echo source $c $(awk "{print \$14+\$15}" /proc/$c/stat) $(grep VmRSS /proc/$c/status | tr -dc 0-9)
   fi
  done
 fi
done
if [ -p /data/adb/afds/runtime/video.fifo ]; then stat -c %a:%u:%g /data/adb/afds/runtime/video.fifo; fi
true"""


def observe(transport):
    adb = ["adb","-t",str(transport),"shell","-T"]
    hz = int(subprocess.check_output(adb + ["getconf CLK_TCK"],timeout=4))
    samples = {}
    for _ in range(130):
        raw = subprocess.check_output(adb + ["su -c " + shlex.quote(QUERY)],timeout=4)
        rows = [line.strip() for line in raw.decode().splitlines() if line.strip()]
        t = float(rows[0])
        if rows[1] != "Enforcing":
            raise RuntimeError("SELinux mismatch")
        if rows[2] in ("recording", "capturing"):
            for row in rows[3:]:
                z = row.split()
                if len(z)==4 and z[0] in ("agent","source"):
                    samples.setdefault((z[0],z[1]),[]).append((t,int(z[2]),int(z[3])))
                elif ":" in row and row!="600:0:0":
                    raise RuntimeError("unsafe FIFO")
        elif samples:
            print("terminal",rows[2],t)
            break
        time.sleep(1)
    else:
        raise TimeoutError("observation incomplete")
    for (name,_),v in samples.items():
        if len(v)>1:
            cpu = (v[-1][1]-v[0][1])*100/hz/(v[-1][0]-v[0][0])
            print(name,len(v),round(cpu,2),"%core",max(x[2] for x in v),"KiB")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("transport",type=int)
    observe(parser.parse_args().transport)
