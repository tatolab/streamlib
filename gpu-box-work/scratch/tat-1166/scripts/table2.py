"""table2.py <run dir>...: set two's rows."""
import sys,json,subprocess,re,statistics as st
S="~/worktrees/scratch/tat-1166/"; L=json.load(open(S+"loads.json"))
for d in sys.argv[1:]:
    p=subprocess.run(["python3",S+"analyse.py",d],capture_output=True,text=True)
    if p.returncode: print(d,"FAILED",p.stderr[-300:]); continue
    r=json.loads(p.stdout); w=[l for l in open(d+"/watch.txt") if "MHz" in l][-7:]; clk=st.median(int(re.search(r"(\d+) MHz",l)[1]) for l in w); f=lambda x:"-" if x is None else f"{x:.2f}"
    mem=[]; cur=None
    for l in open(d+"/watch.txt"):
        if "MHz" in l: cur=0; mem.append(0)
        elif mem and re.match(r"\s+0\s+\d+",l): 
            c=l.split(); mem[-1]+=int(c[-3]) if c[-3].isdigit() else 0
    print(f"{r['run']:42} gpu {f(r.get('gpu_p50'))} {f(r.get('gpu_p95'))} {f(r.get('gpu_p99'))} {f(r.get('gpu_max'))} late {r.get('late')}/{r.get('frames')} missed {r.get('beats_missed')} gap25 {r.get('periods_over_25')} lat99 {f(r.get('lat_p99'))} max {f(r.get('lat_max'))} done99 {f(r.get('submit_to_done_p99'))} MHz {clk:.0f} mem {max(mem)}")
    for k,v in r.items():
        if isinstance(v,dict) and "per_s" in v:
            kind=k[5] if k.startswith("load ") else None; a=L[kind]["steps_per_s_alone"] if kind else None
            print("     ",k,"/s",v["per_s"],"share",f"{v['per_s']/a:.0%}" if a else "-","step p50/p95",f(v["run_p50"]),f(v["run_p95"]),"skipped",v["skipped"],"lockwait",f(v["lock_wait_p50"]),f(v["lock_wait_p95"]),"pacewait",f(v["pace_wait_p50"]),{q:(round(x,2) if isinstance(x,float) else x) for q,x in v.items() if "chunk" in q or "render" in q or "still" in q or "mib" in q})
    print("      overlap",r.get("overlap_run_spans"),"held",r.get("calls_that_held_a_chunk"),r.get("held_chunk_expected_ms"),"warnings",[w for w in r["warnings"] if not re.search(r"Built|Building|Loading|^ \+",w)][:4])
