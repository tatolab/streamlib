"""kill.py <a|stuck> <run dir>: three times beside a measured window: start the load, kill it by PID, let the render settle."""
import ctypes, json, os, pathlib, signal, subprocess, sys, time
kind,out=sys.argv[1],pathlib.Path(sys.argv[2]); script=str(pathlib.Path(__file__).with_name("kill_load.py")); child=None; kills=[]
def die(*_):
    if child and child.poll() is None: child.kill(); child.wait()
    sys.exit(1)
signal.signal(signal.SIGTERM,die); signal.signal(signal.SIGINT,die)
while not (w:=list(out.glob("bench/tat1166-*/window.txt"))): time.sleep(.2)
python=w[0].parent/"project/.venv/bin/python"; time.sleep(8)  # the frames before any load: what is normal for this run
def xids(): return subprocess.run("journalctl -k --no-pager | grep -c Xid",shell=True,capture_output=True,text=True).stdout.strip()
before=xids()
for n in range(3):
    spawned=time.monotonic_ns(); child=subprocess.Popen([python,script,kind],stdout=subprocess.PIPE,stderr=open(out/f"kill-load-{n}.err","w"),text=True,preexec_fn=lambda: ctypes.CDLL(None).prctl(1,9))
    ready=steps=0; began=None
    for line in child.stdout:
        word,at=line.split(); at=int(at)
        if word=="ready": ready=at
        if word=="stuck": began=at; time.sleep(3.0); break
        if word=="step":
            steps+=1
            if ready and at-ready>5e9: began=at; time.sleep(0.05); break
    assert began, f"the load ended by itself: {child.wait()}"
    cmdline=pathlib.Path(f"/proc/{child.pid}/cmdline").read_bytes().split(b"\0")
    assert script.encode() in cmdline and kind.encode() in cmdline and child.poll() is None, cmdline
    at=time.monotonic_ns(); os.kill(child.pid,signal.SIGKILL); child.wait(); gone=time.monotonic_ns()
    kills.append({"pid":child.pid,"spawned_ns":spawned,"ready_ns":ready,"loop_or_step_began_ns":began,"killed_ns":at,"reaped_ns":gone,"steps_before":steps,"xid_lines":[before,xids()]})
    json.dump(kills,open(out/"kills.json","w"),indent=1)
    if xids()!=before: print("NEW XID LINES IN THE KERNEL LOG: stopping"); sys.exit(9)
    time.sleep(7)
