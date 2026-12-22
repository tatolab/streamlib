import os,re
S=os.path.expanduser('~/worktrees/scratch/tat-1095/')
s=open(S+'integrate4.py').read(); exec(s[:s.index("p='pass_lowering/accesses_of_a_lowered_pass.rs'")])
p='pass_lowering/accesses_of_a_lowered_pass.rs'
s=hunks(p,lambda n,a,b:a)
s=R(s,('the_subresources_reached(access, resource, pass_kind);','the_subresources_reached(access, resource, pass_kind, copies_between_two_textures);'))
open(p,'w').write(s)
p=C+'mod.rs'
s=hunks(p,lambda n,a,b:a)
i=s.index('/// Refuse a copy or a mip-chain fill'); j=s.index('fn refuse_what_nothing_wrote')
s=s[:i]+'''/// Refuse a copy or a mip-chain fill where `states` says nothing wrote any
/// level or layer it reads of its source: there are no pixels to read.
'''+s[j:]
s=re.sub(r'        let any_it_reads_is_written = .*?\n        \}\);\n','',s,flags=re.S)
s=re.sub(r'        if (!states\[access\.resource\]\.holds_anything_written\(\)|!any_it_reads_is_written) \{','''        let any_it_reads_is_written = access
            .subresources_of(resource)
            .any(|subresource| states[access.resource].was_written_at(resource, subresource));
        if !any_it_reads_is_written {''',s)
assert s.count('any_it_reads_is_written')==2
open(p,'w').write(s)
p=C+'state_of_each_resource.rs'; s=open(p).read()
s=R(s,('''    pub(super) fn holds_anything_written(&self) -> bool {
        self.0.each().iter().any(|kept| kept.written)
    }

''',''))
open(p,'w').write(s)
