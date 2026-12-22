"""analyse.py <run dir>...: one row per run from its project log, window and GPU completions."""
import json, sys, pathlib, bisect
P=1e9/60
def pct(v,q):
    v=sorted(v); return v[min(len(v)-1,int(round(q*(len(v)-1))))] if v else float("nan")
def row(d):
    d=pathlib.Path(d); b=next((d/"bench").glob("tat1166-*")); w0,w1=map(int,(b/"window.txt").read_text().split())
    frames=[]; inf=[]; skipped={}; held=[]
    for line in open(b/"project/.tatolab/logs/project.jsonl"):
        if '"Scene Render drew a frame"' in line: r=json.loads(line); frames.append((r["host_ts"],r["attrs"]))
        elif '"TAT-1166 inference"' in line: r=json.loads(line); inf.append((r["host_ts"],r["attrs"]))
        elif '"TAT-1166 held"' in line:
            r=json.loads(line)
            if w0<=r["host_ts"]<w1: held.append(r["attrs"]["expected_ns"]/1e6)
        elif "A model skipped a frame" in line:
            r=json.loads(line)
            if w0<=r["host_ts"]<w1: skipped[r["attrs"]["model"]]=skipped.get(r["attrs"]["model"],0)+1
    f=[a for t,a in frames if w0<=t<w1]; o={"run":str(d.parent.name)+"/"+d.name,"seconds":(w1-w0)/1e9,"frames":len(f)}
    if f:
        g=[a["gpu_ms"] for a in f if "gpu_ms" in a]; o.update(gpu_p50=pct(g,.5),gpu_p95=pct(g,.95),gpu_p99=pct(g,.99),gpu_max=max(g),gpu_n=len(g))
        done=[tuple(map(int,l.split("\t")[1:3])) for l in open(d/"completions.tsv") if l.rstrip().endswith("true")]; subs=[s for s,_ in done]
        beg=[a["began_ns"] for a in f]; res=sorted(x%P for x in beg)
        # the beat: the phase that most frame starts follow closely; found as the start of the longest empty arc
        gaps=[(res[(i+1)%len(res)]-res[i])%P for i in range(len(res))]; k=max(range(len(res)),key=gaps.__getitem__); phase=res[(k+1)%len(res)]
        late=0; lat=[]; unmatched=0; beats=set(); dur=[]
        for a in f:
            i=bisect.bisect_left(subs,a["submission_began_ns"]); 
            if i>=len(done) or done[i][0]>a["submission_ended_ns"]: unmatched+=1; continue
            n=int((a["began_ns"]-phase+1000)//P); beats.add(n); t=(done[i][1]-(phase+n*P))/1e6; lat.append(t); dur.append((done[i][1]-done[i][0])/1e6)
        missed=(max(beats)-min(beats)+1)-len(beats) if beats else None
        o.update(late=sum(x>P/1e6 for x in lat),beats_missed=missed,unmatched=unmatched,lat_p50=pct(lat,.5),lat_p95=pct(lat,.95),lat_p99=pct(lat,.99),lat_max=max(lat),submit_to_done_p50=pct(dur,.5),submit_to_done_p99=pct(dur,.99),
          start_after_beat_p99=pct([(x-phase)%P/1e6 for x in beg],.99),widest_empty_arc_ms=max(gaps)/1e6,
          periods_over_25=sum(a.get("frame_period_ms",0)>25 for a in f),two_in_flight=sum(a.get("frames_in_flight",0)>1 for a in f),wait_ms_max=max(a.get("host_waits_on_gpu_work_ms",0) for a in f))
    models={}; o["calls_that_held_a_chunk"]=len(held); o["held_chunk_expected_ms"]=pct(held,.5) if held else None
    for t,a in inf:
        if w0<=t<w1: models.setdefault(a["model"],[]).append(a)
    for m,v in models.items():
        r=[(a["synced_ns"]-a["began_ns"])/1e6 for a in v]; h=[(a["held_ns"]-a["asked_ns"])/1e6 for a in v]; p=[(a["began_ns"]-a["held_ns"])/1e6 for a in v]
        o[m]={"per_s":round(len(v)/o["seconds"],2),"run_p50":pct(r,.5),"run_p95":pct(r,.95),"lock_wait_p50":pct(h,.5),"lock_wait_p95":pct(h,.95),"pace_wait_p50":pct(p,.5),"pace_wait_p95":pct(p,.95),"skipped":skipped.get(m,0),"distinct_frames":len({a["frame_ns"] for a in v}),"pids":sorted({a["pid"] for a in v}),"how":sorted({a["how"] for a in v})}
        if m.startswith("load "):
            o[m].update(allocated_mib=max(a["allocated"] for a in v)>>20,reserved_mib=max(a["reserved"] for a in v)>>20)
            c=[tuple(map(int,q.split(":"))) for a in v for q in a["chunk_spans"].split()]
            if c and f:
                during=[(done[i][1]-t)/1e6 for t,_ in c for i in [bisect.bisect_right(subs,t)-1] if i>=0 and done[i][1]>t]
                hit=sum(1 for t,e in c if (j:=bisect.bisect_right(subs,t))<len(subs) and subs[j]<e)
                d2=[(e-t)/1e6 for t,e in c]
                o[m].update(chunks=len(c),chunk_p50=pct(d2,.5),chunk_p95=pct(d2,.95),chunk_max=max(d2),started_while_render_running=len(during),still_to_run_ms_p50=pct(during,.5),still_to_run_ms_max=max(during,default=0),
                  chunks_a_frame_was_submitted_during=hit,chunk_wait_ms_per_step_p50=pct([a["chunk_waits_ns"]/1e6 for a in v],.5))
    if len(models)==2:
        for name,s in (("overlap_lock_spans","held_ns"),("overlap_run_spans","began_ns")):
            a,b2=[sorted((x[s],x["synced_ns"]) for x in v) for v in models.values()]
            n=0; ms=0.0; j=0
            for x0,x1 in a:
                for y0,y1 in b2:
                    q=min(x1,y1)-max(x0,y0)
                    if q>0: n+=1; ms+=q/1e6
            o[name]=[n,round(ms,3)]
    if (d/"kills.json").exists():
        ks=json.load(open(d/"kills.json")); g=[(a["began_ns"],a.get("gpu_ms",0),a.get("frame_period_ms",0)) for a in f]; quiet=[x[1] for x in g if x[0]<ks[0]["spawned_ns"]]; normal=pct(quiet,.95)
        def recovered(t,limit,run=30):
            v=[x for x in g if x[0]>=t]; n=0
            for i,x in enumerate(v):
                n=n+1 if x[1]<=limit else 0
                if n==run: return round((v[i-run+1][0]-t)/1e6,1)
        o["normal_gpu_p95_before_any_load"]=normal; o["kills"]=[]
        for k in ks:
            t=k["killed_ns"]; near=[x for x in g if t-1e8<=x[0]<t+2e9]; loaded=[x[1] for x in g if k["loop_or_step_began_ns"]-3e9<=x[0]<t and x[0]>k["ready_ns"]]
            o["kills"].append({"loaded_gpu_p50":pct(loaded,.5),"loaded_gpu_p95":pct(loaded,.95),"loaded_gpu_max":max(loaded),"longest_gpu_ms_around":max(x[1] for x in near),"longest_period_ms_around":max(x[2] for x in near),"reaped_after_ms":(k["reaped_ns"]-t)/1e6,"longest_gpu_ms_while_starting":max(x[1] for x in g if k["spawned_ns"]<=x[0]<k["ready_ns"]),
              "back_within_p95_ms":recovered(t,normal),"back_within_p95_plus_10pct_ms":recovered(t,normal*1.1),"xid":k["xid_lines"]})
        o["the_same_test_at_moments_with_no_kill_ms"]=[recovered(g[i][0],normal) for i in range(0,min(200,len(quiet)),50)]
    log=(b/"tatolabd.log").read_text(errors="replace"); plog=(b/"project/.tatolab/logs/project.jsonl").read_text()
    o["device"]=[l.split("Selected Vulkan device: ")[1][:40] for l in log.splitlines() if "Selected Vulkan device: " in l][:1]
    o["high"]=[l[-160:] for l in log.splitlines() if "TAT-1166" in l][:2]
    o["shared"]=json.loads((d/"bench/stress-benchmark.json").read_text())["stress_projects"][b.name]
    o["shared"]=(o["shared"][0] if isinstance(o["shared"],list) else o["shared"]).get("gpu_shared_with","?") if o["shared"] else "?"
    o["cuda"]=[json.loads(l)["attrs"].get("device") for l in plog.splitlines() if "segmenter ready" in l or "depth model ready" in l]
    o["warnings"]=sorted({json.loads(l)["message"][:140] for l in plog.splitlines() if '"level":"warn"' in l or '"level":"error"' in l})[:8]
    return o
if __name__=="__main__":
    for d in sys.argv[1:]:
        o=row(d); print(json.dumps(o,default=str,indent=None if len(sys.argv)>2 else 1)); 
