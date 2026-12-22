# results_b.py: pr-b's gate-results.txt, speed-results.txt and pr-body.md from the logs; what is not in yet is marked OPEN
import os,re,subprocess
H=os.path.expanduser('~'); S=H+'/worktrees/scratch/tat-1095/'; L=H+'/worktrees/logs/tat-1095-'; D=S+'pr-b/'
rd=lambda p: open(p,errors='replace').read()
have=os.path.exists; T='c9ff60ece'
def log(n): return rd(L+n+'.log')
def head(n):
    t=log(n); m=re.search(r'^== (\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)',t,re.M); h=re.search(r'^== HEAD (\S{9})\S* changed-files (\d+)',t,re.M)
    return f'tat-1095-{n}.log, {m[1]}, commit {h[1]}, {h[2]} changed files'
sums=lambda n:[re.sub(r'\s+',' ',x).strip() for x in re.findall(r'^ +Summary.*|^ +(?:FAIL|SIGABRT|TIMEOUT) .*',log(n),re.M)]
finished=lambda n: have(L+n+'.log') and re.search(r'^== rc=\d+',log(n),re.M)
THERE=['== Run on the coordinator\'s machine, not here: lavapipe, validation layer 1.3.275 (here it is 1.4.341), synchronization validation, commit 941c12c4, which is '+T+'\'s patch applied there. From the coordinator\'s summary; the logs are not here.',
 'Full engine library, second lavapipe run, first error aborts: 3808 passed, 10 failed, 75 skipped',
 '    1 failed on the layer\'s own message "timeout waiting for timeline semaphore state, most likely a validation bug"; it passes 3 of 3 alone.',
 '    9 failed in surface_export_staging\'s device_export_and_write_back_tests: 5 SYNC-HAZARD-READ-AFTER-WRITE, 4 SYNC-HAZARD-WRITE-AFTER-WRITE.',
 '    All nine give the same hazard kind on main 232c30aae in the same setup, and part B does not touch that code. All 15 tests of that file pass here with layer 1.4.341, on lavapipe and on the 3090.',
 '    The host waits for the first copy between the two submissions. That the older layer cannot see this wait is the likely cause, not confirmed.',
 '    a_lease_taken_while_the_unleased_service_stops_starts_it_once_it_has_stopped (TAT-1189) did not fail there.','']
S2=['  storedeclared2: 5 of 43 tests fail, by assertion (lavapipe, on the coordinator\'s machine, first error aborts)',
 '      a_graph_entering_in_the_states_an_earlier_one_left_is_sound_after_it_and_its_readers | a_target_is_stored_where_something_reads_it_after | an_image_named_whole_compiles_as_one_named_level_by_level_does | draws_moved_up_and_passes_culled_leave_the_rest_reading_what_they_read_as_declared | every_order_a_random_graph_allows_compiles_to_barriers_the_reference_finds_sound',
 '      a_target_is_stored_where_something_reads_it_after says: the reference finds it sound: an export at (0, 0, 0): it reads what a discard threw away']
o=['Gate results, part B of TAT-1095, commit '+T+', on main 232c30aae','Times are US Eastern. The GPU is an RTX 3090; lavapipe is the CPU driver.','']
o+=['== Gates and graph tests, every commit (graph tests on lavapipe, synchronization validation, first error aborts)']
G=[('ec5b80afd','4eae19953','4eae19953'),('532712236',)*3,('b78e91dcd',)*3,('61014f824',)*3,('c1f1d9727','467d410aa','467d410aa'),('9ee894ca7',)*3,('1b3455acf',)*3,(T,)*3]
for c,g,t in G:
    gate=re.search(r'^GATES.*',log(f'b-{g}-gate'),re.M)[0]; o.append(f'{c}: {gate} ({"gated as "+g+", the same tree before the rebase; " if g!=c else ""}{head(f"b-{g}-gate")})'); o.append(f'    {sums(f"b-{t}-graph")[-1]} ({head(f"b-{t}-graph")})')
o+=['Each gate run: cargo fmt --check, two workspace clippy runs, cargo xtask check-all-source-gates, scripts/run-structure-lints.sh, the word check.',
 'Not counted: one gate run on 68929dc19, an earlier form of the last commit, failed the structure lints and was corrected; one start of the graph tests on '+T+' was stopped for the CI runner and run again in full; the first try of the producer and consumer tests on the 3090, which built nothing on either commit because the test tree lacked the Slang compiler library, so no test ran.','']
o+=['== Full engine library, synchronization validation, first error aborts',f'RTX 3090, hardware tests: {sums("b-"+T+"-hw")[-1]} ({head("b-"+T+"-hw")})',
 f'lavapipe, first run: {sums("b-"+T+"-lvp")[-1]} ({head("b-"+T+"-lvp")})','    failed: shared_native_services::tests::a_lease_taken_while_the_unleased_service_stops_starts_it_once_it_has_stopped',
 '    cause: an existing race this change does not touch: stop_the_service_and_remove_its_socket clears previous_supervisor_is_stopping before the old supervisor, which holds the lock file, is dropped. That is TAT-1189, fixed separately.',
 'Skips: 5 on the 3090 (3 measurement tests marked ignored, 2 that raise a validation error on purpose); lavapipe also skips the 256 tests that need the hardware feature.','']
o+=THERE
o+=['== Stepped pictures of the recorded scene, hashes unchanged ('+head('b-'+T+'-pictures')+')']+['  '+re.sub(r'=+','',x) for x in re.findall(r'^pictures.*',log('b-'+T+'-pictures'),re.M)]+['']
o+=['== Stepped pictures of the two 50-material stress scenes, RTX 3090, 1920x1080, anti-aliasing off, part A (c6f9091ac) against part B ('+T+')']
o+=[f'  {r}: {re.search(r"=+ (.* passed.*?) =+",log("gputime-pictures-"+r))[1]} ({head("gputime-pictures-"+r)})' for r in ('a1','b1','a2','b2')]
o+=['  camera orbiting: 241 time codes, one picture each on both loops of all four runs, the same hash in every run',
 '  cubes moving: the same 25 pictures in every run. The cubes are held at six poses for 12 steps each in place of the project\'s swing.',
 '  Not counted: one run stopped by CI after its project had already failed, one that failed on a mistake in the test, and one of part B with anti-aliasing on, where no picture repeats and so nothing can be compared.','']
rv=rd(S+f'revb-{T}.txt').split('\n# '); rv[0]=rv[0][2:]; red=[]; 
o+=['== Reverts, synchronization validation, on the RTX 3090 except the last, storedeclared2: each undoes one behavior, and the file is restored afterwards']
for b in rv:
    n=b.split()[0]; s=re.search(r'(\d+) tests? run: (\d+) passed(?:, (\d+) failed)?',b)
    if not s: continue
    hz=sorted(set(re.findall(r'SYNC-HAZARD-[A-Z-]+',b))); f=int(s[3] or 0); red.append((n,f,hz)); o.append(f'  {n}: {f} of {s[1]} tests fail'+(f', stopped by the validation layer: {", ".join(hz)}' if hz else ', by assertion')); o.append('      '+b.split('\n')[1].strip())
red.append(('storedeclared2',5,[])); o+=S2
o+=['  Not counted as red:','  storedeclared did not compile, so it tested nothing; storedeclared2 is the corrected one.',
 '  keptname did not compile and is dropped: it compared pass names, and a pass has a name only in test builds, so production code has none to compare.','']
o+=['== A producer and its consumer in one compile, the same two test files on each commit']
o+=['  lavapipe, on the coordinator\'s machine, part B and main 232c30aae: every printed line is identical, and no SYNC-HAZARD in either.',
 '    A linked consumer sees the producer\'s new picture.','    In a loop the reader sees this compile\'s picture when the producer comes first in node order, else the one before.','    Two nodes in a chain behind a loop have the same depth.',
 '    One test fails on both the same way: a consumer copying a surface its producer first writes in the same compile is refused (RunRefused). Main already does this; it goes to TAT-1182.']
for c,w in ((T,'part B'),('232c30aae','main')):
    o.append(f'  RTX 3090, {w} ({c}): '+f'{[x for x in sums(f"which-{c}-hw") if "Summary" in x][0]} ({head(f"which-{c}-hw")})')
o+=['    The 4 changed files are the two test files and the two lines that name them. The one failure is the same test on both, a_consumer_copying_a_surface_its_producer_first_writes_in_the_same_compile_runs (RunRefused), and neither log has a SYNC-HAZARD.',
 '    What each node saw is identical. Two printed lines differ, only in which node of the chain handed in first, which is thread timing.']
open(D+'gate-results.txt','w').write(re.sub(re.escape(H),'~','\n'.join(o)+'\n'))
sp=['Speed results, part B of TAT-1095, RTX 3090, release builds, 10 s measured a run.','main is 852be048f, from before part A. Part A is c6f9091ac, the same tree as main 232c30aae. Part B is '+T+'.','The three alternate within each round; values are in round order.',
'From about round 4 of cubes moving, all three got about 0.5 ms slower: Chrome was in use on the desktop. So compare within a round: the "B minus" lines do.',
'No containers ran. No run was stopped or left out.',subprocess.run(['python3',S+'speedbench_b.py'],capture_output=True,text=True).stdout,
'== Where the GPU time goes: one instrumented run per commit and scene, medians of 600 frames, microseconds',
'cubes moving      part A: frame 10446, MaterialX draws 4700    part B: frame 8628, MaterialX draws 2925',
'camera orbiting   part A: frame  7102, MaterialX draws 4605    part B: frame 5820, MaterialX draws 3130',
'Per frame of 54 passes, part A to part B: rendering scopes 53 to 22, targets loaded 68 to 6, barriers before passes 120 to 58, targets not stored 0 to 2, passes culled 0 and 0.','',
'== Kept compiles, one instrumented 32 s run a scene','scene              compiles of retained programs, last at    hits after that','two scenes         16, 6.1 s                                 2924 in 24.4 s, no miss','camera orbiting    8, 14.9 s                                 1095 in 18.2 s, no miss','cubes moving       10, 16.3 s                                813 in 14.1 s, no miss',
'With cubes moving, 1376 one-shot lists of one pass each were also compiled in those 14.1 s, about 2 a frame. A one-shot list never keeps its compile. They were not traced or timed on their own.','']
open(D+'speed-results.txt','w').write(re.sub(re.escape(H),'~','\n'.join(sp)))
b=rd(D+'draft/body-text.md'); R=lambda k,f: b.replace(k,rd(D+'draft/'+f).strip())
n=len(red); hz=[x for x in red if x[2]]; green=[x[0] for x in red if not x[1]]
for k,f in (('@@TESTS','tests.md'),('@@REVERTS','reverts.md'),('@@SPEED','speed.md'),('@@GATES','gates.md'),('@@NOTES\n','notes.md')): b=b.replace(k,rd(D+'draft/'+f).strip()+('\n' if k.endswith('\n') else ''))
b=b.replace('@NRED@',str(n-len(green))).replace('@GREEN@',', '.join(green) or 'none').replace('@WHICH@','11 of the 12 tests pass on each, with no synchronization hazard, and what each node sees is identical')
b=b.split('\n',1)[1].lstrip('\n') # the title line lives in title.txt
tpl=open(H+'/worktrees/scratch/pr-body-template.md','rb').read().split(b'\n')[:2]
open(D+'pr-body.md','wb').write(b'\n'.join(tpl)+b'\n\n'+b.rstrip('\n').encode()+b'\n')
print('red',n-len(green),'green',green,'hazard',[x[0] for x in hz])
