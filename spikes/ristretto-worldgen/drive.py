import json
import os
import queue
import re
import subprocess
import sys
import threading
import time

name, workdir, limit = sys.argv[1], sys.argv[2], float(sys.argv[3])
command = sys.argv[4:]
result = {"name": name}
log = open(f"{name}.log", "w", encoding="utf-8")
start = time.monotonic()
proc = subprocess.Popen(command, cwd=workdir, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                        stderr=subprocess.STDOUT, text=True, errors="replace", bufsize=1)
lines = queue.Queue()
peak = {"rss": 0, "children": 0}


def reader():
    for line in proc.stdout:
        log.write(f"{time.monotonic() - start:9.3f} {line}")
        log.flush()
        lines.put((time.monotonic(), line))
    lines.put(None)


def sampler():
    while proc.poll() is None:
        try:
            with open(f"/proc/{proc.pid}/status") as f:
                peak["rss"] = max(peak["rss"], int(re.search(r"VmHWM:\s+(\d+)", f.read()).group(1)))
            kids = 0
            for task in os.listdir(f"/proc/{proc.pid}/task"):
                with open(f"/proc/{proc.pid}/task/{task}/children") as f:
                    kids += len(f.read().split())
            peak["children"] = max(peak["children"], kids)
        except (OSError, AttributeError):
            pass
        time.sleep(0.25)


threading.Thread(target=reader, daemon=True).start()
threading.Thread(target=sampler, daemon=True).start()


def rss():
    return round(peak["rss"] / 1024)


class Stop(Exception):
    pass


def send(text):
    try:
        proc.stdin.write(text + "\n")
        proc.stdin.flush()
    except OSError as error:
        raise Stop(f"stdin closed: {error}") from error


def wait_line(pattern, deadline):
    while True:
        left = deadline - time.monotonic()
        if left <= 0:
            raise Stop(f"timeout waiting for {pattern}")
        try:
            item = lines.get(timeout=left)
        except queue.Empty:
            continue
        if item is None:
            raise Stop(f"process ended while waiting for {pattern}")
        if re.search(pattern, item[1]):
            return item


def area(label, x0, z0, size):
    begin = time.monotonic()
    for x in range(x0, x0 + size, 16):
        for z in range(z0, z0 + size, 16):
            send(f"forceload add {x * 16} {z * 16} {x * 16 + 255} {z * 16 + 255}")
    pending = {(x, z) for x in range(x0, x0 + size) for z in range(z0, z0 + size)}
    total, last = len(pending), begin
    error = None
    while pending:
        now = time.monotonic()
        if now - begin > limit:
            error = "timeout"
            break
        for x, z in sorted(pending)[:64]:
            send(f"execute if loaded {x * 16} 0 {z * 16} run say C{x}_{z}")
        until = now + 0.25
        while (left := until - time.monotonic()) > 0:
            try:
                item = lines.get(timeout=left)
            except queue.Empty:
                break
            if item is None:
                raise Stop(f"process ended in {label}")
            found = re.search(r"C(-?\d+)_(-?\d+)\s*$", item[1])
            if found:
                key = (int(found[1]), int(found[2]))
                if key in pending:
                    pending.discard(key)
                    last = item[0]
    done = total - len(pending)
    seconds = (last if not error else time.monotonic()) - begin
    result[label] = {"chunks": done, "of": total, "seconds": round(seconds, 2),
                     "chunks_per_second": round(done / seconds, 2) if seconds else None, "peak_mib": rss()}
    if error:
        raise Stop(f"{label}: {error}")


try:
    at, line = wait_line(r"Done \([\d.,]+s\)!", start + limit)
    result["server_done_seconds"] = round(at - start, 2)
    result["server_done_line"] = line.strip()[-60:]
    result["server_done_peak_mib"] = rss()
    send("tick freeze")
    area("spawn_area", -8, -8, 16)
    result["world_ready_seconds"] = round(time.monotonic() - start, 2)
    area("new_terrain", 100, 100, 32)
    send("save-all flush")
    wait_line(r"Saved the game", time.monotonic() + limit)
    send("stop")
    proc.wait(timeout=limit)
except (Stop, subprocess.TimeoutExpired) as error:
    result["failure"] = str(error)
    if proc.poll() is None:
        try:
            send("stop")
            proc.wait(timeout=60)
        except (Stop, subprocess.TimeoutExpired):
            proc.kill()
            proc.wait()
result["exit_code"] = proc.returncode
result["peak_mib"] = rss()
result["child_processes"] = peak["children"]
print(json.dumps(result, indent=1))
with open(f"{name}.json", "w") as f:
    json.dump(result, f, indent=1)
