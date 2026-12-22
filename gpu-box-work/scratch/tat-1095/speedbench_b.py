# speedbench_b.py: every run of part B's stress rounds, by round, as text for speed-results.txt
import json,os,statistics as st
B=os.path.expanduser('~/worktrees/scratch/tat-1095/bench/'); C='virtual-set-50-materials-'
N={'main':'main 852be048f','speed':'part A c6f9091ac','b':'part B c9ff60ece'}
part=lambda s,p:[x['median_ms'] for x in s['submission_split'] if x['part']==p][0]
K=[('whole frame',lambda s:s['whole_frame']['median_ms']),('recording',lambda s:part(s,'recording')),('binding resolution',lambda s:part(s,'binding resolution')),('GPU time',lambda s:s['gpu_time']['median_ms']),('frame period p99',lambda s:s['frame_period']['p99_ms']),('frame gaps',lambda s:s['gaps'])]
def val(tag,l,r,proj): return json.load(open(f'{B}{tag}/{l}-{r}/stress-benchmark.json'))['stress_projects'][proj]['scene_renders']
for tag,proj,n in (('b-c9ff60ece-cubes',C+'cubes-moving',8),('b-c9ff60ece','two-scene-renders',3),('b-c9ff60ece',C+'camera-orbiting',3)):
    for i in range(len(val(tag,'b',1,proj))):
        print(f'\n{proj}, scene render {i+1}, {n} rounds (ms; gaps are a count)')
        for k,f in K:
            V={l:[f(val(tag,l,r,proj)[i]) for r in range(1,n+1)] for l in N}
            fmt=(lambda x:f'{x:6.0f}') if 'gaps' in k else (lambda x:f'{x:6.2f}')
            print(' ',k)
            for l in N: print(f'    {N[l]:18}',' '.join(map(fmt,V[l])),f'| median {st.median(V[l]):.2f} range {min(V[l]):.2f}-{max(V[l]):.2f}')
            for x in ('main','speed'):
                d=[b-a for a,b in zip(V[x],V['b'])]; print(f'    B minus {"main" if x=="main" else "part A":10}',' '.join((f'{y:+6.0f}' if 'gaps' in k else f'{y:+6.2f}') for y in d),f'| median {st.median(d):+.2f}')
