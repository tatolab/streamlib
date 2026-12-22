# oldnew.py <tree>: TEMPORARY: 686e4086's compile, verbatim, beside the new one, over random graphs. Never committed.
import sys,os,subprocess
T=sys.argv[1].rstrip('/'); P='runtime/streamlib-engine/src/core/context/gpu_context/render_graph_compile/'
show=lambda f: subprocess.check_output(['git','-C',os.path.expanduser('~/worktrees/tat-1095-a'),'show','686e40863:'+P+f],text=True)
m=show('mod.rs'); i=m.index('/// Compile `graph` with its passes in the order it holds them.')
body=m[i:]
body='use std::collections::{BTreeMap, btree_map::Entry};\nuse super::super::*;\nuse super::super::scope_of_an_access::AccessScope;\nuse old_planning::{BarrierBatchBeingPlanned, OneTransition};\n#[path = "old_planning.rs"]\nmod old_planning;\n'+body.replace('SubresourceState::standing_for_every_one_of(subresource_states)','SubresourceState::standing_for_every_one_of(subresource_states.iter().copied())')
D=T+'/'+P+'tests/'
open(D+'old_compile.rs','w').write(body)
b=show('barrier_planning.rs').replace('use super::subresource_states::BarrierNeeded;','use super::super::super::BarrierNeeded;')
b=b[b.index('use std::ops'):]
open(D+'old_planning.rs','w').write(b)
s=open(D+'mod.rs').read(); open(D+'mod.rs','w').write(s.replace('mod reference_checker;','#[allow(dead_code, unused_imports)]\nmod old_compile;\nmod reference_checker;'))
f=D+'every_topological_order_tests.rs'
open(f,'a').write('''
#[test]
fn tmp_old_and_new_plans_are_equal_over_random_graphs() {
    let mut random = Xorshift(0x1357_9bdf_2468_ace1);
    let (mut ok, mut refused, mut mixed) = (0, 0, 0);
    for number in 0..60000 {
        let resources = random_resources(&mut random);
        let passes = (0..2 + random.below(8) as usize)
            .map(|number| {
                let pass = random_pass(&mut random, &resources, number);
                if random.one_in(4) { pass } else { with_samples_repeated(&mut random, &resources, pass) }
            })
            .collect();
        let graph = RenderGraphOfOneCompile { resources, passes };
        let new = compile_the_render_graph(&graph);
        let old = super::old_compile::compile_the_render_graph(&graph);
        assert_eq!(old, new, "graph {number}: {graph:#?}");
        if new.is_ok() { ok += 1 } else { refused += 1 }
        mixed += usize::from(samples_an_image_whole_and_in_part(&graph));
    }
    println!("OLDNEW equal over {ok} compiled and {refused} refused graphs, {mixed} mixing whole and partial samples of one image");
}
''')
