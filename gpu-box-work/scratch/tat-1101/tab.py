import json,collections,sys
C=collections.Counter(); r=sys.argv[1]
for l in open(f'{r}/virtual-set-1080p/project/.tatolab/logs/project.jsonl'):
    if 'T1101 image allocated' in l:
        a=json.loads(l)['attrs']; C[(str(a['exported']).lower()=='true',a['width'],a['height'],a['levels'],a['layers'],a['format'],a['usage'],a['site'].split('::')[-1])]+=1
for e in (True,False): print('exported' if e else 'private',sum(v for k,v in C.items() if k[0]==e))
for k,v in sorted(C.items(),key=lambda x:(not x[0][0],-x[0][1]*x[0][2])): print(v,k)
