def sub(p,*prs):
    t=open(p).read()
    for a,b in prs:
        assert t.count(a)==1,(p,a[:80],t.count(a)); t=t.replace(a,b)
    open(p,'w').write(t)
