import re,os,sys,statistics as st
for log in sys.argv[1:]:
    t=open(os.path.expanduser(f'~/worktrees/logs/tat-1095-{log}.log')).read(); d={}; tree=None
    for l in t.splitlines():
        m=re.match(r'=== round (\d+) (\S+)',l)
        if m: tree='main' if m[2].endswith('main') else 'branch'
        m=re.search(r'members_on_the_beat=(\w+).*median_us=(\d+) p95_us=(\d+)',l)
        if m: d.setdefault((m[1]=='true',tree),[]).append((int(m[2]),int(m[3])))
    print(log, re.search(r'^== (\S+ \S+)',t)[1])
    for on in (False,True):
        for tr in ('branch','main'):
            v=d.get((on,tr),[]); 
            if not v: continue
            a=[x[0] for x in v]; b=[x[1] for x in v]
            print(f"  {'on ' if on else 'off'} {tr:6} n={len(v)} median mean {st.mean(a):.0f} ({min(a)}-{max(a)}) p95 mean {st.mean(b):.0f} ({min(b)}-{max(b)})  medians {a}  p95s {b}")
