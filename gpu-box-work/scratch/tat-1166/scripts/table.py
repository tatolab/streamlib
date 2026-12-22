import sys,json,subprocess
for d in sys.argv[1:]:
    r=json.loads(subprocess.run(["python3","~/worktrees/scratch/tat-1166/analyse.py",d],capture_output=True,text=True).stdout)
    f=lambda x:f"{x:.2f}" if isinstance(x,(int,float)) else str(x)
    print(r["run"],"| gpu",f(r.get("gpu_p50")),f(r.get("gpu_p95")),f(r.get("gpu_p99")),f(r.get("gpu_max")),"| late",r.get("late"),"/",r.get("frames"),"missed",r.get("beats_missed"),"gap",r.get("periods_over_25"),"| lat",f(r.get("lat_p50")),f(r.get("lat_p99")),f(r.get("lat_max")),"| sub-done",f(r.get("submit_to_done_p50")),f(r.get("submit_to_done_p99")))
    for k,v in r.items():
        if isinstance(v,dict) and "per_s" in v: print("   ",k,{a:(round(b,2) if isinstance(b,float) else b) for a,b in v.items()})
    print("    overlap",r.get("overlap_run_spans"),r.get("overlap_lock_spans"),{k:v for k,v in r.items() if "chunk" in k or "kill" in k})
