# speed3.py <log>...: the measured waits and timers of speedb.sh / timedb.sh logs, per tree
import re,os,sys,statistics as st
N={'tat-1095':'B','tat-1095-a':'A','tat-1095-main':'main'}
for log in sys.argv[1:]:
    t=open(os.path.expanduser(f'~/worktrees/logs/tat-1095-{log}.log')).read(); d={}; tm={}; tree=None
    for l in t.splitlines():
        m=re.match(r'=== round (\d+) (\S+)',l)
        if m: tree=N[m[2]]
        m=re.search(r'members_on_the_beat=(\w+).*median_us=(\d+) p95_us=(\d+)',l)
        if m: d.setdefault((m[1]=='true',tree),[]).append((int(m[2]),int(m[3])))
        m=re.match(r'TIMER (\w+) (\S+) n=(\d+) median_us=([\d.]+)',l)
        if m: tm.setdefault((m[1],m[2]),{}).setdefault(tree,[]).append(float(m[4]))
    print(log, re.search(r'^== (\S+ \S+)',t)[1], 'failures', len(re.findall('FAIL|panicked',t)))
    for on in (False,True):
        for tr in ('B','A','main'):
            v=d.get((on,tr))
            if v: a,b=zip(*v); print(f"  {'on ' if on else 'off'} {tr:4} n={len(v)} median mean {st.mean(a):.0f} ({min(a)}-{max(a)}) p95 mean {st.mean(b):.0f} ({min(b)}-{max(b)})  medians {list(a)}  p95s {list(b)}")
    for k,v in sorted(tm.items()): print(f"  {k[0]:3} {k[1]:28} "+'  '.join(f"{tr} {st.mean(v[tr]):.1f} (n={len(v[tr])})" for tr in ('main','A','B') if tr in v))
