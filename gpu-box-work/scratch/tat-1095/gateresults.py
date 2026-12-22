# gateresults.py: pr-a-speed/gate-results.txt, from the logs of c6f9091ac
import os,re
H=os.path.expanduser('~'); L=H+'/worktrees/logs/tat-1095-'; out=[]
def read(n): return open(L+n+'.log',errors='replace').read()
def head(n,t):
    m=re.search(r'^== (\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)',t,re.M); h=re.search(r'^== HEAD (\S{9})\S* changed-files (\d+)',t,re.M)
    return f'tat-1095-{n}: {m[1]} HEAD {h[1]} changed files {h[2]}'
def sec(title,n,pat):
    t=read(n); out.append(f'{title}   {head(n,t)}')
    out.extend('  '+l.strip()[:200] for l in re.findall(pat,t,re.M)); out.append('')
F='a-c6f9091ac-'
sec('GATES (BASE=686e40863)',F+'gate',r'^--- rc=.*|^GATES.*')
S=r'^ +Summary.*|^ +(?:FAIL|FLAKY|SIGABRT|TIMEOUT) .*'
sec('Full engine lib, lavapipe, sync validation, abort on error',F+'lvp',S)
sec('Full engine lib, RTX 3090, hardware tests, sync validation, abort on error',F+'hw',S)
sec('Stepped picture hashes',F+'pictures',r'^pictures.*|^build-runtime exit.*')
sec('Old and new planning compared over random graphs (a temporary test, its 4 files removed after the run)',F+'oldnew',r'^ *OLDNEW.*|^ +Summary.*')
t=read(F+'reverts'); out.append('Reverts, lavapipe, sync validation: each breaks one behavior, and every one is caught by an assertion   '+head(F+'reverts',t))
for b in t.split('### REVERT ')[1:]:
    name=b.split()[0]; s=re.search(r'Summary.*',b)[0]
    hazard=sorted(set(re.findall(r'SYNC-HAZARD-[A-Z-]+|VUID-[\w-]+',b)))
    out.append(f'  {name}: {s}'+(f'  validation: {hazard}' if hazard else ''))
    out += ['      '+x for x in dict.fromkeys(x.split('::')[-1] for x in re.findall(r'^ *FAIL .*',b,re.M))]
out.append('')
out.append('Skips: 3 ignored measurement tests and 2 tests the profile excludes, which raise a validation error on purpose; lavapipe also skips the 256 hardware tests. No test was rerun to make a run pass.'); out.append('')
out.append('Superseded runs, on earlier versions of this commit')
for n,note in [('chk-speed1','clippy stopped on vendored crates; run again without them'),('a-gate1',''),('a-reverts','entrylayoutonly stayed green: no test compared the entry state; the test added since fails under it'),('a-state1','the first entry-state test'),('a-reverts-entry',''),('a-4a64c3a78-gate','the module files lint failed; the module moved into its folder'),('a-4a64c3a78-lvp-stopped','the hardware run after it was stopped, since the gate had failed'),('a-review1','did not compile'),('a-review2','')]:
    t=read(n); r=re.findall(r'^== rc=(\d+)',t,re.M); s=re.findall(r'Summary.*',t)
    res='GATES '+re.search(r'^GATES (.*)',t,re.M)[1] if 'GATES fail' in t else (f'{t.count("### REVERT")} reverts, {len(re.findall(r"### REVERT .* rc 100",t))} failing' if '### REVERT' in t else (s[-1] if s else 'clippy'))
    out.append(f'  {head(n,t)}  rc={r[-1] if r else "none"}  {res}'+(f'  ({note})' if note else ''))
o='\n'.join(out)+'\n'; o=o.replace(H,'~')
open(H+'/worktrees/scratch/tat-1095/pr-a-speed/gate-results.txt','w').write(o)
