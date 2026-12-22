# results.py: gate-results.txt from the logs themselves
import re,os
H=os.path.expanduser('~'); L=H+'/worktrees/logs/tat-1095-'; S=H+'/worktrees/scratch/tat-1095/'
r=lambda n:open(L+n+'.log').read() if os.path.exists(L+n+'.log') else ''
o=[]
def head(n):
    m=re.search(r'^== (\S+ \S+) .*\n== HEAD (\S+) changed-files (\d+)',r(n),re.M); return f'{m[1]} HEAD {m[2][:9]} changed files {m[3]}' if m else 'NOT RUN'
o.append('GATES (BASE=origin/main 852be048f)   tat-1095-gate-f4: '+head('gate-f4'))
o+=['  '+x for x in re.findall(r'^--- rc.*|^GATES.*',r('gate-f4'),re.M)]
for n,w in(('lvp-f4','Full engine lib, lavapipe, sync validation, abort on error'),('hw-f4','Full engine lib, RTX 3090, hardware tests, sync validation, abort on error')):
    o+=['',w+'   tat-1095-'+n+': '+head(n),'  '+(re.findall(r'Summary.*',r(n)) or ['?'])[-1]]
o+=['','Stepped picture hashes   tat-1095-pictures-f4: '+head('pictures-f4')]+['  '+x for x in re.findall(r'^(?:build-runtime|pictures).*',r('pictures-f4'),re.M)]
o+=['','Repeats, lavapipe   tat-1095-repeat-f4: '+head('repeat-f4')]+['  '+x for x in re.findall(r'^RUN.*',r('repeat-f4'),re.M)]
for n,w in(('beat-branch-f4b','branch'),('beat-main-f4b','main'),('beat-main-f4','main, earlier round')):
    t=r(n); runs=re.findall(r'^RUN.*',t,re.M)
    o+=['',f'Graphics and frame program tests together, lavapipe, {w}   tat-1095-{n}: '+head(n),f'  {len(runs)} runs, {sum("rc=0" not in x for x in runs)} with a failure']+['  '+x for x in runs]+['  '+x.strip()[:260] for x in re.findall(r'.*FrameProgramCompilesCounted.*',t)]
o+=['','REVERTS on 436d1d0c0, each alone, RTX 3090, sync validation, abort on error; every file restored after (changed files 0)']
def reverts(f):
    for b in open(S+f).read().split('# ')[1:]:
        l=b.splitlines(); n=l[0].split()[0]; s=re.search(r'(\d+) passed(?:, (\d+) failed)?',l[0]); red=s and s[2]
        why=', '.join(dict.fromkeys(re.findall(r'^      ! (\S+)',b,re.M))) or ('assertion' if red else '')
        o.append(f'  {n:14} {"RED  " if red else "GREEN"} {why or "no test fails"}   {l[1].strip()[:200] if len(l)>1 else ""}')
reverts('rev-f4.txt')
if os.path.exists(S+'rev-host.txt'): reverts('rev-host.txt')
open(S+'pr-a/gate-results.txt','w').write('\n'.join(o).replace(H,'~')+'\n')
