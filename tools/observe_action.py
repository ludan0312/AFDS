"""T09 read-only observer. Startup and owner clicks are external."""
import argparse
from pathlib import Path
import time
from observe_idle import sample


def watch(read, ack=None):
    first = last = ready = end = pid = None
    running = stopped = 0
    max_gap = 0
    transition = False
    while True:
        t, fields = read()
        if first is None:
            first = t
        if last is not None:
            max_gap = max(max_gap, t-last)
            if not 0 < t-last <= 4:
                raise RuntimeError("sampling gap")
        last = t
        off = fields == ["absent", "stopped"]
        if ack is not None:
            if not off:
                raise RuntimeError(f"unexpected service {t} {fields}")
            if ready is None:
                ready = t
                print("READY stopped", t, flush=True)
            if end is None and ack.exists():
                end = t
                print("owner report received", t, flush=True)
        elif not off:
            if end is not None or transition:
                raise RuntimeError(f"unexpected residual {t} {fields}")
            if (len(fields) == 3 and fields[0].startswith("serve=")
                    and fields[0][6:].isdigit() and fields[1:] == ["600:0:0","idle"]):
                pid = pid or fields[0]
                if fields[0] != pid:
                    raise RuntimeError("changed PID")
                running += 1
                if running == 1:
                    print("START", first, pid, flush=True)
                if ready is None and t-first >= 30:
                    ready = t
                    print("READY", t, running, pid, flush=True)
            elif ready is not None and fields in ([pid,"absent","stopped"],
                                                    [pid,"600:0:0","stopped"]):
                transition = True
                print("split sample during exit", t, flush=True)
            else:
                raise RuntimeError(f"unexpected {t} {fields}")
        elif ready is None:
            raise RuntimeError("early stop")
        elif end is None:
            end = t
            print("STOPPED", t, flush=True)
        if off:
            stopped += 1
        if end is not None and t-end >= 10 and stopped >= 3:
            print("SUMMARY", first, ready, end, t, running, stopped, round(max_gap, 2), flush=True)
            return
        if ready is not None and end is None and t-ready > 180:
            raise TimeoutError("no confirmed stop or acknowledgement")
        time.sleep(0.32)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("transport", type=int)
    parser.add_argument("--ack", type=Path)
    opts = parser.parse_args()
    if opts.ack and opts.ack.exists():
        parser.error("use a fresh acknowledgement path")
    watch(lambda: sample(opts.transport), opts.ack)
