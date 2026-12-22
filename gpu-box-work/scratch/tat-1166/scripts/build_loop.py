"""build_loop.py <run dir>: TensorRT builds of the depth model back to back through the measured window."""
import json,os,pathlib,signal,subprocess,sys,time
out=pathlib.Path(sys.argv[1]); S=os.path.expanduser("~/worktrees/scratch/tat-1166"); child=None; done=[]
def end(*_):
    if child and child.poll() is None: child.kill(); child.wait()
    json.dump(done,open(out/"builds.json","w"),indent=1); sys.exit(0)
signal.signal(signal.SIGTERM,end); signal.signal(signal.SIGINT,end)
while not (w:=list(out.glob("bench/tat1166-*/window.txt"))): time.sleep(.05)
while True:
    a=time.monotonic_ns(); child=subprocess.Popen([S+"/tensorrt-venv/bin/python",S+"/build_engine.py",str(out/"built.engine"),S+"/engines/depth-float16.onnx"],stdout=open(out/"build.log","a"),stderr=subprocess.STDOUT); rc=child.wait(); done.append({"pid":child.pid,"started_ns":a,"ended_ns":time.monotonic_ns(),"rc":rc}); json.dump(done,open(out/"builds.json","w"),indent=1)
    if rc: sys.exit(rc)
