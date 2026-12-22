import os
S=os.path.expanduser('~/worktrees/scratch/tat-1095/')
s=open(S+'integrate4.py').read(); exec(s[:s.index("p='pass_lowering/accesses_of_a_lowered_pass.rs'")])
p=C+'mod.rs'
def pick(n,a,b):
    a=a.replace('            self.touched[resource] = true;\n','').replace('    touched: Vec<bool>,\n','').replace('    touched: &[bool],\n','')
    return a+b if n==0 else a
s=hunks(p,pick)
assert 'touched' not in s, [l for l in s.split('\n') if 'touched' in l]
open(p,'w').write(s)
p=C+'what_is_read_after.rs'
s=hunks(p,lambda n,a,b:a+'}\n\n'+b)
if 'fn nothing_reads_what_it_writes' not in s: raise SystemExit('nothing_reads lost')
i=s.index('        let mut writes = needs'); j=s.index('    /// Stand before the pass')
s=s[:i]+'''        let mut writes = needs
            .each()
            .filter(|(.., scope)| scope.writes_anything())
            .peekable();
        writes.peek().is_some()
            && writes.all(|(resource, reached, _)| {
                let written = &self.graph.resources[resource];
                written.after_the_graph == AfterTheGraph::HeldForThePassesAlone
                    && most_of(self.of_each_resource[resource].over(written, reached))
                        == ReadAfter::ByNothing
            })
    }

'''+s[j:]
open(p,'w').write(s)
p=C+'tests/every_topological_order_tests.rs'
s=hunks(p,lambda n,a,b:a+'}\n\n'+b); open(p,'w').write(s)
