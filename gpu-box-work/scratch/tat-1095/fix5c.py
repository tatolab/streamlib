import sys
R=sys.argv[1]+'/runtime/streamlib-engine/src/core/context/gpu_context/render_graph_compile/'
def E(f,*prs):
    s=open(R+f).read()
    for a,b in prs:
        assert s.count(a)==1,(f,a,s.count(a)); s=s.replace(a,b)
    open(R+f,'w').write(s)
E('what_is_read_after.rs',
("    /// Whether nothing reads any of what the pass needing `needs` writes; never\n    /// for a pass that writes nothing the graph names.\n","    /// Whether the pass needing `needs` writes only what is held for the\n    /// passes alone, and nothing reads any of it; never for a pass that writes\n    /// nothing the graph names.\n"),
("                let index = self.graph.resources[*resource].subresource_index(*level, *layer);\n                self.of_each_subresource[*resource][index] == ReadAfter::ByNothing\n","                let written = &self.graph.resources[*resource];\n                let index = written.subresource_index(*level, *layer);\n                written.after_the_graph == AfterTheGraph::HeldForThePassesAlone\n                    && self.of_each_subresource[*resource][index] == ReadAfter::ByNothing\n"),
("/// The passes of `order`, in it, but for each that writes only what no pass\n/// left after it reads and nothing reads once the graph is done.","/// The passes of `order`, in it, but for each that writes only what is held\n/// for the passes alone and no pass left after it reads."))
E('tests/every_topological_order_tests.rs',
("/// A write of a pass of `graph` that `order` leaves out which a pass `order`\n/// runs reads, or which is there once the graph is done for later work to\n/// read; followed forwards from the write through the passes as declared.","/// A write of a pass of `graph` that `order` leaves out into what is there\n/// once the graph is done, or which a pass `order` runs reads, followed\n/// forwards from the write through the passes as declared."),
("            for key in written {\n","            let resource = &graph.resources[access.resource];\n            if resource.after_the_graph != AfterTheGraph::HeldForThePassesAlone {\n                return Some(format!(\"culled {culled} wrote {}, which is kept\", resource.name));\n            }\n            for key in written {\n"),
)
s=open(R+'tests/every_topological_order_tests.rs').read()
i=s.index("                match ends_it {"); j=s.index("    None\n}\n",i)
s=s[:i]+'''                if let Some(pass) = ends_it
                    && scopes_of(pass, key).any(|scope| !scope.reads.is_nothing())
                {
                    return Some(format!("pass {pass} reads {key:?}, which culled {culled} wrote"));
                }
            }
        }
    }
'''+s[j:]
open(R+'tests/every_topological_order_tests.rs','w').write(s)
s=open(R+'tests/culled_pass_tests.rs').read().rstrip()+'''

/// Fail-without-fix: cull by what reads each write alone, and a draw into an
/// image that outlives the graph is lost where a later one clears over it.
#[test]
fn a_draw_into_a_kept_image_runs_though_the_next_clears_over_it() {
    let clear = |name| draw(name, &[], 2, TargetLoad::Clear);
    assert_eq!(passes_that_run(vec![clear("one"), clear("other")]), [0, 1]);
}
'''
open(R+'tests/culled_pass_tests.rs','w').write(s)
