import re,subprocess
files=subprocess.run("git grep -lE 'register_texture_with_layout|TextureRegistration::new\\(|update_layout\\(|update_texture_registration_layout|of_a_texture_staying_in_the_allocating_process\\(' -- runtime sdk packages",shell=True,capture_output=True,text=True).stdout.split()
def close(s,i):
    d=0
    while True:
        if s[i]=='(':d+=1
        elif s[i]==')':
            d-=1
            if d==0:return i
        i+=1
pat=re.compile(r'(\.register_texture_with_layout|TextureRegistration::new|\.update_layout|\.update_texture_registration_layout|::of_a_texture_staying_in_the_allocating_process)\(')
for f in files:
    s=open(f).read(); o=s; pos=0; out=''
    while (m:=pat.search(s,pos)):
        e=close(s,m.end()-1); args=s[m.end():e]
        name=m.group(1)
        # last top-level argument
        depth=0;cuts=[0]
        for k,c in enumerate(args):
            if c in '([{':depth+=1
            elif c in ')]}':depth-=1
            elif c==',' and depth==0:cuts.append(k+1)
        parts=[args[a:b] for a,b in zip(cuts,cuts[1:]+[len(args)])]
        idx=len(parts)-1 if parts[-1].strip() else len(parts)-2
        last=parts[idx]; core=last.strip().rstrip(',').strip()
        if 'access_left' not in core and 'TextureAccessLeft' not in core and ('ayout' in core):
            new='TextureAccessLeft::never_written()' if core.endswith('VulkanLayout::UNDEFINED') else f'TextureAccessLeft::visible_to_every_later_command({core})'
            parts[idx]=last.replace(core,new)
            args=''.join(parts)
        if name=='.update_layout': name='.note_the_access_left'
        out+=s[pos:m.start()]+name+'('+args+')'; pos=e+1
    out+=s[pos:]
    if out!=o:
        open(f,'w').write(out); print(f, out.count('TextureAccessLeft'))
