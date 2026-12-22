import sys,numpy as n
from PIL import Image
for d in sys.argv[2:]:
    import os
    a=n.load(d); t=d.split('/')[-4]+'-'+d.split('/')[-2]
    Image.fromarray(a[...,:3]).resize((960,540)).save(f'{sys.argv[1]}/{t}.png'); print(t)
