# per_frame.py STRACE [LAST_N]
# Splits the Scene Render helper's syscalls (all its threads, by the process the frame
# records come from) into frames at each "Scene Render drew a frame" record, and tallies
# each frame's exchanges with the engine by socket and kind.
import re, sys, collections
path = sys.argv[1]; last_n = int(sys.argv[2]) if len(sys.argv) > 2 else 30
tasks_of = {}  # tid -> tgid, from the .tasks.<pid> files beside the trace
import glob, os
for f in glob.glob(path.rsplit('.strace', 1)[0] + '.tasks.*'):
    tgid = f.rsplit('.', 1)[1]
    for tid in open(f).read().split():
        tasks_of[tid] = tgid
lines = open(path, errors='replace').read().splitlines()
scene_tgid = None
for l in lines:
    if 'Scene Render drew a frame' in l:
        scene_tgid = tasks_of.get(l.split()[0], l.split()[0]); break
print('scene render helper', scene_tgid)
frames = []; current = collections.Counter()
for l in lines:
    tid = l.split()[0]
    if tasks_of.get(tid, tid) != scene_tgid:
        continue
    if 'poll(' in l and 'pipe:' in l:
        continue
    m = re.search(r'\s(\w+)\((\d+)<(UNIX[^,\]]*)[:,\[]?(.*?)>', l)
    if 'resumed>' in l:
        if '<... recvfrom resumed>' in l and not 'EAGAIN' in l:
            current['answer received (blocking recv returned)'] += 1
        continue
    m = re.search(r'\s(\w+)\((\d+)<([^>]*(?:->[^>]*)?)>', l)
    if not m:
        continue
    call, fd, desc = m.groups()
    if '.event' in desc:
        key = f'{call} iox2-event' + (' EAGAIN' if 'EAGAIN' in l else '')
    elif desc.startswith('UNIX:'):
        key = f'{call} unix-dgram fd{fd}'
    elif desc.startswith('UNIX-STREAM'):
        op = re.search(r'\\"op\\":\\"([a-z_]+)\\"', l)
        if call.startswith('send') or call.startswith('write'):
            if op:
                key = f'{call} stream fd{fd} op={op.group(1)}'
            elif re.search(r'"\\0\\0', l) or ', 4,' in l:
                key = f'{call} stream fd{fd} length-prefix'
            else:
                key = f'{call} stream fd{fd} other'
        else:
            key = f'{call} stream fd{fd}'
    else:
        key = f'{call} {desc[:40]}'
    current[key] += 1
    if (call.startswith('send') or call.startswith('write')) and ('{\\"' in l or '"{' in l) and 'op\\":\\"log' not in l:
        n = re.search(r'= (\d+)$', l)
        current['JSON bytes sent, debug record left out'] += int(n.group(1)) if n else 0
    if 'Scene Render drew a frame' in l:
        frames.append(current); current = collections.Counter()
print('frames recorded in the trace:', len(frames))
tail = frames[-last_n:]
summary = collections.Counter()
for f in tail:
    summary[tuple(sorted(f.items()))] += 1
for shape, n in summary.most_common():
    print(f'{n} frames of the last {len(tail)}:')
    for k, v in shape:
        print(f'    {v:3d}  {k}')
