# benchread.py <tag>: medians per project/metric/label over runs
import json,sys,glob,os,statistics as st,collections
d=os.path.expanduser('~/worktrees/scratch/tat-1095/bench/'+sys.argv[1]); D=collections.defaultdict(lambda:collections.defaultdict(list))
def leaf(r,name,v):
    pass
for f in sorted(glob.glob(d+'/*/stress-benchmark.json')):
    lab=os.path.basename(os.path.dirname(f)).rsplit('-',1)[0]; j=json.load(open(f))
    if '-k' in sys.argv: print(json.dumps(j)[:3000]); sys.exit()
    for pn,p in j['stress_projects'].items():
        for i,r in enumerate(p.get('scene_renders',[])):
            def walk(o,path):
                if isinstance(o,dict):
                    if 'median_ms' in o: D[(pn,i+1,path)][lab].append(o['median_ms'])
                    else:
                        for k,v in o.items(): walk(v,path+'.'+k if path else k)
                elif isinstance(o,list):
                    for v in o:
                        if isinstance(v,dict) and 'part' in v: walk(v,path+'.'+str(v['part']))
                elif isinstance(o,(int,float)) and ('gap' in path or 'frames' in path): D[(pn,i+1,path)][lab].append(o)
            walk(r,'')
for k,v in D.items(): print(k[0][:44],k[1],k[2],'|',' | '.join(f"{l}: "+'/'.join(f"{x:.2f}" for x in xs)+f" med {st.median(xs):.2f}" for l,xs in v.items()))
