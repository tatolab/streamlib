import json,glob,os,statistics as st
S=os.path.expanduser("~/worktrees/scratch/tat-1166"); out={}
for m,d in (("depth","float16"),("segmentation","float32")):
    t={}
    for f in glob.glob(f"{S}/jobs/{m}-{d}-*-r[12]/form.json"):
        r=json.load(open(f)); t.setdefault(r["form"],[]).append(r["median_ms"])
    t={k:st.mean(v) for k,v in t.items() if k!="eager"}
    if t: b=min(t,key=t.get); out[m]=b if not b.startswith("tensorrt") else f"{S}/engines/{m}-{d}{b[8:]}.engine"; print(m,t,out[m])
json.dump(out,open(S+"/compiled.json","w"))
