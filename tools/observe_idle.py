"""Bounded, read-only developer check for a user-driven WebUI exit."""
import argparse
import subprocess
import time

QUERY = """a=/data/adb/modules/afds/bin/afds-agent
s=/data/adb/afds/runtime/control.sock
getprop ro.product.device
getenforce
read t rest </proc/uptime
echo "$t"
for n in $(pidof afds-agent); do
    [ "$(readlink /proc/$n/exe)" = "$a" ] || continue
    if grep -aq serve /proc/$n/cmdline 2>/dev/null; then echo "serve=$n"; fi
done
if [ -S "$s" ]; then stat -c %a:%u:%g "$s" || exit 2
elif [ -e "$s" ] || [ -L "$s" ]; then exit 3
else echo absent; fi
"$a" status"""


def sample(transport):
    result = subprocess.run(
        ["adb", "-t", str(transport), "shell", "-T", "su -c '" + QUERY + "'"],
        check=True, capture_output=True, timeout=4)
    lines = result.stdout.decode().split()
    if lines[:2] != ["myron", "Enforcing"]:
        raise RuntimeError("target or SELinux mismatch")
    return float(lines[2]), lines[3:]


def observe(transport, expected_pid, seconds, check_only):
    started = time.monotonic()
    count = stopped = 0
    while time.monotonic() - started < seconds:
        stamp, fields = sample(transport)
        count += 1
        if fields == [f"serve={expected_pid}", "600:0:0", "idle"] and not stopped:
            if count == 1 or count % 10 == 0:
                print(stamp, count, *fields, flush=True)
        elif fields == ["absent", "stopped"] and count > 1 and not check_only:
            stopped += 1
            print(stamp, count, "no service", *fields, flush=True)
            if stopped == 3:
                print("SUMMARY stopped", count, "samples", flush=True)
                return
        else:
            raise RuntimeError(f"unexpected sample {stamp} {fields}")
        time.sleep(0.65)
    print("SUMMARY timeout" if not check_only else "SUMMARY idle", count, "samples", flush=True)
    if not check_only or count < 3:
        raise SystemExit(2)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("transport", type=int)
    parser.add_argument("pid", type=int)
    parser.add_argument("--check-only", action="store_true")
    args = parser.parse_args()
    observe(args.transport, args.pid, 5 if args.check_only else 180, args.check_only)
