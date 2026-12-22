# split.py: per-frame mean us of each timer, over the last 3 full windows of 3 s, frames from stress-benchmark.json
import glob,os,json,sys
S=os.path.expanduser('~/worktrees/scratch/tat-1095/'); tag=sys.argv[1]; pref=sys.argv[2:] or ['main=tat-1095-main','a=tat-1095-a']
out={}
for x in pref:
    lab,tree=x.split('=')[:2]
    for run in sorted(glob.glob(S+f'bench/{tag}/{lab}-*/stress-benchmark.json')):
        for pi,(pn,p) in enumerate(json.load(open(run))['stress_projects'].items()):
            sr=p['scene_renders']; fr=sum(r['frames'] for r in sr)/10.0
            files=sorted(glob.glob(S+f'ticks/{tree}-*.tsv'),key=os.path.getmtime)
            f=files[pi]
            blocks=[b for b in open(f).read().split('\n\n') if b.strip()][-4:-1]
            t={}
            for b in blocks:
                for l in b.strip().split('\n'):
                    n,k,med,mean,c=l.split('\t'); t.setdefault(k,[0,0]); v=float(c) if k.startswith('n-') else float(mean)
                    t[k][0]+=v*float(n)
            out.setdefault(pn,{})[lab]={k:v[0]/(3*3.0*fr) for k,v in t.items()}
            out[pn][lab]['whole_ms']=[r['whole_frame']['median_ms'] for r in sr]; out[pn][lab]['gaps']=[r['gaps'] for r in sr]
for pn,o in out.items():
    print('##',pn,'(per Scene Render frame, mean us; n- are counts)'); labs=list(o)
    print('%-34s'%'',*['%10s'%l for l in labs])
    for k in sorted(set().union(*o.values())):
        print('%-34s'%k,*[('%10.1f'%o[l].get(k,0) if not isinstance(o[l].get(k,0),list) else str(o[l][k])) for l in labs])
