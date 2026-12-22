# Classify a helper's syscalls from `strace -f -yy -s 400 -tt` output.
# Prints, per fd description and syscall, how many calls, and for socket writes the
# first JSON keys of each payload ("rpc"/"op") so requests separate from log records.
import re, sys, collections
calls = collections.Counter()
payload_kinds = collections.Counter()
line_re = re.compile(r'^(?:\[pid\s+\d+\]\s+|\d+\s+)?[\d:.]+\s+(\w+)\((\d+)<([^>]*)>(.*)$')
for line in open(sys.argv[1], errors='replace'):
    m = line_re.match(line)
    if not m:
        continue
    syscall, fd, desc, rest = m.groups()
    if 'resumed' in line:
        continue
    kind = re.sub(r'\d+', 'N', desc) if not desc.startswith('/') else desc
    calls[(syscall, kind, desc)] += 1
    if syscall in ('write', 'sendto', 'sendmsg', 'writev') and 'UNIX' in desc:
        ops = re.findall(r'\\"(rpc|op|kind|type)\\":\\"([a-z_]+)\\"', rest) or re.findall(r'"(rpc|op|kind|type)":"([a-z_]+)"', rest)
        payload_kinds[(desc, tuple(ops[:3]))] += 1
for (syscall, kind, desc), n in sorted(calls.items(), key=lambda x: -x[1]):
    print(f"{n:8d} {syscall:10s} {desc}")
print("--- socket write payloads ---")
for (desc, ops), n in sorted(payload_kinds.items(), key=lambda x: -x[1]):
    print(f"{n:8d} {desc} {ops}")
