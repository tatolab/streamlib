# tail2.py <tags>: per run: gaps, frame-period p99, and the node's own time outside every measured part in slow and ordinary frames
import sys,os,glob,statistics as st
P='virtual-set-50-materials-cubes-moving'; B=os.path.expanduser('~/worktrees/scratch/tat-1095/bench/')
E=['pass building','wire and hand-off','engine typed decode','binding resolution','recording','engine other']
agg={}
q=lambda v,p: sorted(v)[min(len(v)-1,int(len(v)*p))]
for tag in sys.argv[1].split(','):
    for d in sorted(glob.glob(B+tag+'/*/'+P)):
        lab=d.split('/')[-2]; l=lab.rsplit('-',1)[0]
        if not os.path.exists(d+'/frames.tsv'): continue
        rows=[x.rstrip('\n').split('\t') for x in open(d+'/frames.tsv')]; h=rows[0]
        F=[]
        for i,x in enumerate(rows[1:]):
            f=dict(zip(h,x))
            try: eng=sum(float(f[e]) for e in E); F.append((i,float(f['whole frame']),float(f['frame period'] or 0),eng,int(f['host time ns'])))
            except ValueError: pass
        rest=[f[1]-f[3] for f in F]; med=st.median(rest); spikes=[f for f in F if f[1]-f[3]>med+3]
        per=[f[2] for f in F]
        gaps=sum(p>25 for p in per)
        gi=[f[0] for f in F if f[2]>25]
        si={f[0] for f in spikes}
        near=sum(1 for g in gi if si&{g-1,g,g+1})
        sp=[b[0]-a[0] for a,b in zip(spikes,spikes[1:])]
        a=agg.setdefault(l,[]); a.append((gaps,q(per,.99),st.median(f[3] for f in F),q([f[3] for f in F],.99),med,len(spikes),st.median(f[1]-f[3]-med for f in spikes) if spikes else 0))
        print(f'{tag}/{lab:8} gaps {gaps:3} ({near} beside a spike) period p99 {q(per,.99):6.2f} | engine+building med {st.median(f[3] for f in F):5.2f} p99 {q([f[3] for f in F],.99):5.2f} | rest med {med:5.2f}, spikes {len(spikes)} of +{a[-1][6]:.2f} ms, every {st.median(sp) if sp else 0} frames')
for l,a in agg.items(): print(l,'runs',len(a),'medians',[round(st.median(x[i] for x in a),2) for i in range(7)])
