# compare the stress pictures of two commits: orbit by time code (place % 241), cubes by the pictures of each pose's hold
import json,os,itertools,collections,numpy as np
O=os.path.expanduser('~/worktrees/scratch/tat-1095/pictures-out/')
def load(s,l):
    p=O+f'{s}-{l}/pictures.json'; return json.load(open(p)) if os.path.exists(p) else None
def diff(s,a,ha,b,hb):
    try: x,y=np.load(O+f'{s}-{a}/{ha[:16]}.npy'),np.load(O+f'{s}-{b}/{hb[:16]}.npy')
    except FileNotFoundError: return 'not kept'
    d=np.abs(x.astype(float)-y.astype(float)); return f'{(d.max(axis=-1)>0).sum()} pixels differ, most by {d.max()} of dtype {x.dtype}'
L=['b1','c1','b2','c2']
for s in ('camera-orbiting','cubes-moving'):
    D={l:load(s,l) for l in L}; D={l:d for l,d in D.items() if d}
    print('==',s,{l:(d['shape'],len(d['pictures']),d['pictures'][0][0],len({p[2] for p in d['pictures']})) for l,d in D.items()})
    if s=='camera-orbiting':
        M={}
        for l,d in D.items():
            m=collections.defaultdict(set)
            for n,_,h in d['pictures']: m[n%241].add(h)
            M[l]=m; print(' ',l,'time codes',len(m),'drawing one picture on both loops:',sum(len(v)==1 for v in m.values()))
        for x,y in itertools.combinations(M,2):
            bad=[k for k in M[x] if M[x][k]!=M[y].get(k)]; print(' ',x,y,'time codes differing',len(bad),bad[:6],[diff(s,x,min(M[x][k]),y,min(M[y][k])) for k in bad if k%40==0][:3])
    else:
        C={}
        for l,d in D.items():
            r=[(h,len(list(g))) for h,g in itertools.groupby(p[2] for p in d['pictures'])]
            C[l]=collections.Counter(p[2] for p in d['pictures']); print(' ',l,'runs of one picture',len(r),[n for _,n in r][:20])
        for x,y in itertools.combinations(C,2):
            ox,oy=set(C[x])-set(C[y]),set(C[y])-set(C[x]); print(' ',x,y,'pictures only in one:',len(ox),len(oy),'of',len(C[x]),len(C[y]),'seen',[C[x][h] for h in ox][:8],[C[y][h] for h in oy][:8])
