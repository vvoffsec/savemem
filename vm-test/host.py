"""Starts the throwaway Windows 11 VM, collects what guest.ps1 sends, and writes the summary.

usage: host.py <windows.iso> <test files folder> <output folder>
"""
import hashlib, json, os, re, shutil, socket, subprocess, sys, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

iso, files, out = sys.argv[1:4]
work = os.path.abspath("vm")
os.makedirs(work, exist_ok=True)
os.makedirs(out, exist_ok=True)
end = threading.Event()
state = {"last": time.time(), "installed": False, "failed": [], "notes": [], "done": False}


class Qmp:
    def __init__(self, path):
        for _ in range(100):
            try:
                self.s = socket.socket(socket.AF_UNIX)
                self.s.connect(path)
                break
            except OSError:
                time.sleep(0.2)
        self.f = self.s.makefile("rw")
        self.f.readline()
        self.lock = threading.Lock()
        self("qmp_capabilities")

    def __call__(self, command, **arguments):
        with self.lock:
            self.f.write(json.dumps({"execute": command, "arguments": arguments}) + "\n")
            self.f.flush()
            while line := self.f.readline():
                m = json.loads(line)
                if m.get("event") in ("SHUTDOWN", "RESET", "GUEST_PANICKED", "SUSPEND", "SUSPEND_DISK", "STOP"):
                    print("--- VM event:", m["event"], m.get("data"), time.strftime("%H:%M:%S", time.gmtime(m["timestamp"]["seconds"])), flush=True)
                if "return" in m or "error" in m:
                    return m

    def shot(self, name):
        return self("screendump", filename=os.path.abspath(f"{out}/{name}.png"), format="png")


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0))).decode("utf-8", "replace")
        url = urlsplit(self.path)
        name = re.sub(r"[^\w.-]", "_", parse_qs(url.query).get("name", ["x"])[0])
        state.update(last=time.time(), installed=True)
        if url.path == "/log":
            print(body, flush=True)
            with open(f"{out}/log.txt", "a") as f:
                f.write(body + "\n")
        elif url.path == "/file":
            with open(f"{out}/{name}", "w") as f:
                f.write(body)
        elif url.path == "/shot":
            try:
                qmp.shot(name)
            except (OSError, ValueError) as e:
                print("no picture:", e, flush=True)
        elif url.path == "/keys":  # "alt+spc n o t e": keys pressed one after the other, + = together
            for combo in body.split():
                qmp("send-key", keys=[{"type": "qcode", "data": k} for k in combo.split("+")])
                time.sleep(0.4)
        elif url.path in ("/fail", "/done"):
            state["done"] |= url.path == "/done"
            if url.path == "/fail":
                print("FAILED:", body, flush=True)
                state["failed"].append(body)
            end.set()
        self.send_response(200)
        self.end_headers()

    def log_message(self, *a):
        pass


def summary():
    what = open(f"{files}/what.txt").read().strip()
    plan = {"search": ["before-1", "before-2", "search-off", "swap-search", "after-1"],
            "desktop": ["before-1", "swap-desktop", "before-2", "both", "broken-desktop", "after-1"]}[what]
    r = {}
    for s in plan:
        if os.path.exists(f"{out}/{s}.json"):
            r[s] = json.load(open(f"{out}/{s}.json", encoding="utf-8-sig"))
    mb = lambda b: f"{b / 2**20:.0f} MB"
    lines = [f"# SaveMem's swaps in a clean Windows 11 VM: {what}", ""]
    base = [r[s]["used"] for s in plan if s in r and s.startswith(("before", "after"))]
    if base:
        middle = sum(base) / len(base)
        lines += [f"Windows as it comes used {mb(middle)} on average, between {mb(min(base))} and {mb(max(base))} over {len(base)} restarts. "
                  f"A difference smaller than about {mb(max(base) - min(base))} may be chance.", "",
                  "| After a restart | In use | Difference | Committed | Windows' own part | WinRust's part |", "|---|---|---|---|---|---|"]
        for s, x in r.items():
            diff = "" if s.startswith(("before", "after")) else f"{(x['used'] - middle) / 2**20:+.0f} MB"
            lines.append(f"| {s} | {mb(x['used'])} | {diff} | {mb(x['commit'])} | {mb(x['windows'])}, {mb(x['windowsCommit'])} committed | {mb(x['winrust'])}, {mb(x['winrustCommit'])} committed |")
        lines += ["", "The parts of each step:"] + [f"- {s}: {x['parts']}" for s, x in r.items()]
    problems = [f"{s}: {p}" for s, x in r.items() for p in x["problems"]] + state["notes"] + state["failed"]
    problems += [f"{s} is missing" for s in plan if s not in r]
    lines += ["", "## Problems", ""] + ([f"- {p}" for p in problems] or ["None."])
    with open(f"{out}/summary.md", "w") as f:
        f.write("\n".join(lines) + "\n")
    print("\n".join(lines), flush=True)
    return problems


ACCEL = os.environ.get("VM_ACCEL", "kvm")
PAUSE = float(os.environ.get("VM_PAUSE", "120"))  # seconds between two looks at the VM


def start(attempt, new=True):
    """A new VM with an empty disk, or the same VM again after it ended."""
    global qmp
    if new:
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", f"{work}/disk.qcow2", "80G"], check=True)
        shutil.copy("/usr/share/OVMF/OVMF_VARS_4M.fd", f"{work}/vars.fd")
    if os.path.exists(f"{work}/qmp"):
        os.remove(f"{work}/qmp")
    # The options that make Windows faster in a VM may also be what freezes it now and then, so a second try goes without them.
    cpu = "max" if ACCEL != "kvm" else "host,hv_relaxed,hv_spinlocks=0x1fff,hv_vapic,hv_time" if attempt == 1 else "host"
    print(f"--- VM number {attempt}, -cpu {cpu}", flush=True)
    vm = subprocess.Popen([
        "qemu-system-x86_64", "-machine", f"q35,accel={ACCEL}", "-cpu", cpu, "-smp", "4", "-m", os.environ.get("VM_MB", "8192"),
        "-drive", "if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd",
        "-drive", f"if=pflash,format=raw,file={work}/vars.fd",
        "-drive", f"if=none,id=disk,file={work}/disk.qcow2,cache=unsafe,discard=unmap", "-device", "ide-hd,drive=disk,bus=ide.0,bootindex=1",
        "-drive", f"if=none,id=win,media=cdrom,readonly=on,file={iso}", "-device", "ide-cd,drive=win,bus=ide.1,bootindex=2",
        "-drive", f"if=none,id=test,media=cdrom,readonly=on,file={work}/test.iso", "-device", "ide-cd,drive=test,bus=ide.2",
        "-netdev", "user,id=net", "-device", "e1000e,netdev=net", "-device", "qemu-xhci", "-device", "usb-tablet",
        "-action", "shutdown=pause",  # a Windows that switches itself off stays there to be looked at
        "-vga", "std", "-display", "none", "-rtc", "base=localtime", "-qmp", f"unix:{work}/qmp,server=on,wait=off"])
    qmp = Qmp(f"{work}/qmp")
    # "Press any key to boot from CD", only the first time. Later the disk comes first.
    for _ in range(int(os.environ.get("VM_KEYS", "20")) if new else 0):
        qmp("send-key", keys=[{"type": "qcode", "data": "ret"}])
        time.sleep(1)
    state["last"] = time.time()
    return vm


if __name__ == "__main__":
    subprocess.run(["xorriso", "-as", "mkisofs", "-quiet", "-J", "-r", "-V", "SMTEST", "-o", f"{work}/test.iso", files], check=True)
    server = ThreadingHTTPServer(("127.0.0.1", 8099), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    attempt, resets, n, same, before = 1, 0, 0, 0, None
    ends = 0  # times the VM ended or switched itself off after the install
    vm = start(attempt)
    while not end.wait(PAUSE):
        n += 1
        name = f"progress-{n:03}"
        code = vm.poll()
        try:
            off = code is None and qmp("query-status")["return"]["status"] == "shutdown"
        except (OSError, TypeError):  # it ends right now
            code, off = vm.wait(60), False
        if code is not None or off:
            how = "Windows switched itself off" if off else f"QEMU ended with {code}"
            print(f"--- {how} (at {name})", flush=True)
            subprocess.run("free -m; sudo dmesg | tail -n 15", shell=True)
            if off:
                qmp.shot(f"{name}-off")
            ends += 1
            if not state["installed"] or ends == 4:
                state["failed"].append(f"{how} {ends} times, so the test stopped")
                break
            state["notes"].append(f"{how} at {time.strftime('%H:%M', time.gmtime())} UTC, and was started again")
            if off:
                vm.kill()
                vm.wait()
            vm, same, before = start(attempt, new=False), 0, None
            continue
        qmp.shot(name)
        with open(f"{out}/{name}.png", "rb") as f:
            picture = hashlib.sha256(f.read()).digest()
        same = same + 1 if picture == before else 0
        before = picture
        quiet = (time.time() - state["last"]) / PAUSE
        # Windows Setup always has something moving, so a picture that stands still for ten minutes is a frozen VM.
        if not state["installed"] and (same >= 5 or quiet > 35):
            print(f"--- Frozen during the install at {name}: {qmp('query-status')}", flush=True)
            if attempt == 3:
                state["failed"].append("the VM froze during the install three times")
                break
            vm.kill()
            vm.wait()
            attempt, same, before = attempt + 1, 0, None
            vm = start(attempt)
        # Every step sends something at least every 15 minutes. After a reset, guest.ps1 does the same step again.
        elif state["installed"] and quiet > 13:
            print(f"--- No answer for a while at {name}: {qmp('query-status')}", flush=True)
            if resets == 3:
                state["failed"].append("the VM stopped answering too often; the last progress picture shows where")
                break
            resets += 1
            state["notes"].append(f"Windows stopped answering at {name}, and the VM was reset")
            qmp("system_reset")
            state["last"] = time.time()
    if vm.poll() is None:
        qmp.shot("last")
        vm.kill()
    print(f"--- VMs started: {attempt}, resets: {resets}", flush=True)
    if not state["done"] and not state["failed"]:
        state["failed"].append("the test did not finish")
    sys.exit(bool(summary()))
