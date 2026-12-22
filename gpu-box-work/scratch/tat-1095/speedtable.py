# speedtable.py: the tables of pr-a-speed/speed-section.md, from the raw runs
import json,glob,os,statistics as st,random
B=os.path.expanduser('~/worktrees/scratch/tat-1095/bench/')
def runs(tags,label,proj):
    r=[]
    for t in tags:
        for f in sorted(glob.glob(f'{B}{t}/{label}-[0-9]*/stress-benchmark.json')):
            p=json.load(open(f))['stress_projects'].get(proj)
            if p and p.get('scene_renders'):
                one={'tag':t}; S=p['scene_renders']; m=lambda k: st.mean(k(s) for s in S)
                one['whole']=m(lambda s:s['whole_frame']['median_ms']); one['p99']=max(s['frame_period']['p99_ms'] for s in S); one['gaps']=sum(s['gaps'] for s in S)
                for part in ('recording','binding resolution'): one[part]=m(lambda s:[x['median_ms'] for x in s['submission_split'] if x['part']==part][0])
                r.append(one)
    return r
C='virtual-set-50-materials-'
if __name__=='__main__':
    for proj in ('two-scene-renders',C+'cubes-moving',C+'camera-orbiting'):
        print('##',proj)
        for label,tags in (('main',['final1']),('fix',['final1']),('a',['plain2','fast1','fix1','fix2','tail8'])):
            r=runs(tags,label,proj); print(label,len(r),end=' ')
            for k in ('whole','recording','binding resolution','gaps','p99'):
                v=[x[k] for x in r]; print(f'| {k} {st.median(v):.2f} ({min(v):.2f}-{max(v):.2f})',end=' ')
            print()
    both=['fix1','fix2','tail8','final1']; P=C+'cubes-moving'
    m,f=runs(both,'main',P),runs(both,'fix',P); 
    for l,r in (('main',m),('fix',f)): print(l,len(r),{t:[x['gaps'] for x in r if x['tag']==t] for t in both},'gaps mean',round(st.mean(x['gaps'] for x in r),2),'p99 mean/median',round(st.mean(x['p99'] for x in r),2),round(st.median(x['p99'] for x in r),2),'whole median',round(st.median(x['whole'] for x in r),2))
    random.seed(1)
    for k in ('gaps','p99','whole'):
        a=[x[k] for x in f]; b=[x[k] for x in m]; d=st.mean(a)-st.mean(b); al=a+b; n=0
        for _ in range(100000): random.shuffle(al); n+= sum(al[:len(a)])/len(a)-sum(al[len(a):])/len(b)>=d-1e-12
        print(k,'diff',round(d,3),'one-sided p',n/1e5)
