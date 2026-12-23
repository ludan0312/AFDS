"""Host-only P1-A observer. No state-changing commands."""
import sys
import time
from observe_idle import sample


def monitor(read):
    order = ["stopped", "idle", "pending", "authorized", "stopped"]
    counts = [0] * len(order)
    phase = 0
    pid = None
    start = time.monotonic()
    while time.monotonic() - start < 240:
        t, fields = read()
        if fields == ["absent", "stopped"]:
            state = "stopped"
        elif (len(fields) == 3 and fields[0].startswith("serve=")
              and fields[0][6:].isdigit() and fields[1] == "600:0:0"
              and fields[2] in order[1:4]):
            pid = pid or fields[0]
            if pid != fields[0]:
                raise RuntimeError("service PID changed")
            state = fields[2]
        else:
            raise RuntimeError(f"inconsistent sample {t} {fields}")
        if state != order[phase]:
            if not counts[phase] or order[phase+1:phase+2] != [state]:
                raise RuntimeError(f"unexpected transition {order[phase]} -> {state} at {t}")
            phase += 1
        counts[phase] += 1
        if counts[phase] == 1 or phase or counts[phase] % 30 == 0:
            print(t, phase, *fields, flush=True)
        if phase == 4 and counts[phase] == 3:
            print("SUMMARY", counts, flush=True)
            return counts
        time.sleep(0.35)
    raise TimeoutError("observation window ended")


if __name__ == "__main__":
    transport = int(sys.argv[1])
    monitor(lambda: sample(transport))
