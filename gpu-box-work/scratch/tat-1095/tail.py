# tail.py <tag,tag> [project]: every cubes-moving frame pooled by label: slow frames against the median, part by part
import sys,os,glob,statistics as st
P=sys.argv[2] if len(sys.argv)>2 else 'virtual-set-50-materials-cubes-moving'
B=os.path.expanduser('~/worktrees/scratch/tat-1095/bench/')
by={}
for tag in sys.argv[1].split(','):
    for d in sorted(glob.glob(B+tag+'/*/'+P)):
        lab=d.split('/')[-2]; l,r=lab.rsplit('-',1)
        f=d+'/frames.tsv'
        if not os.path.exists(f): continue
        rows=[x.rstrip('\n').split('\t') for x in open(f)]; h=rows[0]
        by.setdefault(l,[]).append((tag+'/'+r,h,[dict(zip(h,x)) for x in rows[1:]]))
def num(x):
    try: return float(x)
    except: return None
for l,runs in by.items():
    h=runs[0][1]; fr=[f for _,_,x in runs for f in x]
    cols=[c for c in h if num(fr[5][c]) is not None]
    w=[c for c in h if c.startswith('whole')][0] if any(c.startswith('whole') for c in h) else sys.exit(str(h))
    s=sorted(fr,key=lambda f:num(f[w]) or 0); n=len(s); slow=s[int(n*.98):]; mid=s[int(n*.3):int(n*.7)]
    print('==',l,'runs',len(runs),'frames',n)
    for c in cols:
        v=[num(f[c]) for f in slow]; m=[num(f[c]) for f in mid]
        v=[x for x in v if x is not None]; m=[x for x in m if x is not None]
        if v and m: print(f'  {c:32} mid {st.mean(m):9.3f}  slow2% {st.mean(v):9.3f}  extra {st.mean(v)-st.mean(m):8.3f}')
