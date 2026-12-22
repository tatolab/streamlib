import sys
p=sys.argv[1]+'/runtime/streamlib-engine/src/core/context/gpu_context/render_graph_compile/tests/every_topological_order_tests.rs'
s=open(p).read()
def r(a,b):
    global s
    assert s.count(a)==1,a; s=s.replace(a,b)
r('''        culled += usize::from(compiled.order.len() < pass_count);
''','''        assert!(
            the_passes_run_keep_every_dependency_between_them(&graph, &compiled.order),
            "graph {graph_number} runs in {:?} against a dependency\\n{graph:#?}",
            compiled.order
        );
        if let Some(lost) = a_culled_write_something_reads(&graph, &compiled.order) {
            panic!("graph {graph_number}: {lost}\\n{graph:#?}\\n{compiled:#?}");
        }
        culled += usize::from(compiled.order.len() < pass_count);
''')
r('''/// A graph compiled in its declared order may still move a draw up''','''/// Whether `order` runs the passes it names of `graph` as the dependencies
/// between them alone allow, the rest gone from the graph.
fn the_passes_run_keep_every_dependency_between_them(
    graph: &RenderGraphOfOneCompile,
    order: &[usize],
) -> bool {
    let mut declared = order.to_vec();
    declared.sort_unstable();
    let of_those_run = RenderGraphOfOneCompile {
        resources: graph.resources.clone(),
        passes: declared
            .iter()
            .map(|pass| graph.passes[*pass].clone())
            .collect(),
    };
    let places: Vec<usize> = order
        .iter()
        .filter_map(|pass| declared.binary_search(pass).ok())
        .collect();
    keeps_every_dependency(
        declared.len(),
        &dependencies_between_the_passes(&of_those_run),
        &places,
    )
}

/// A write of a pass of `graph` that `order` leaves out which a pass `order`
/// runs reads, or which is there once the graph is done for later work to
/// read; followed forwards from the write through the passes as declared.
fn a_culled_write_something_reads(
    graph: &RenderGraphOfOneCompile,
    order: &[usize],
) -> Option<String> {
    let scopes_of = |pass: usize, wanted| {
        graph.passes[pass]
            .accesses
            .iter()
            .map(|access| subresources_named(graph, access))
            .filter(move |(_, keys)| keys.contains(&wanted))
            .map(|(scope, _)| scope)
    };
    for culled in (0..graph.passes.len()).filter(|pass| !order.contains(pass)) {
        for access in &graph.passes[culled].accesses {
            let (scope, written) = subresources_named(graph, access);
            if !scope.writes_anything() {
                continue;
            }
            for key in written {
                let mut run_after = (culled + 1..graph.passes.len())
                    .filter(|pass| order.contains(pass))
                    .filter(|pass| scopes_of(*pass, key).next().is_some());
                let ends_it = run_after.find(|pass| {
                    scopes_of(*pass, key).any(|scope| !scope.reads.is_nothing())
                        || scopes_of(*pass, key).all(|scope| scope.discards)
                });
                match ends_it {
                    Some(pass) if scopes_of(pass, key).any(|scope| !scope.reads.is_nothing()) => {
                        return Some(format!("pass {pass} reads {key:?}, which culled {culled} wrote"));
                    }
                    None if graph.resources[key.0].after_the_graph
                        != AfterTheGraph::HeldForThePassesAlone =>
                    {
                        return Some(format!("{key:?}, which culled {culled} wrote, is kept"));
                    }
                    _ => {}
                }
            }
        }
    }
    None
}

/// A graph compiled in its declared order may still move a draw up''')
r("check_one_graph_after_another, reads_what_nothing_wrote,\n","check_one_graph_after_another, reads_what_nothing_wrote, subresources_named,\n")
open(p,'w').write(s)
