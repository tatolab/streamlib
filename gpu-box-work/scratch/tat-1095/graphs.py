# graphs.py <tree>: temporary; log each different compiled graph once with its pass names, and every pass list's GPU times
import sys,os
R=sys.argv[1].rstrip('/'); G=R+'/runtime/streamlib-engine/src/core/context/gpu_context/'
D=os.path.expanduser('~/worktrees/scratch/tat-1095/graphs')+'/'+os.path.basename(R)
LOG='''
/// Temporary.
pub(crate) fn log_for_the_gpu_time_question(line: &str, once: bool) {
    use std::io::Write as _;
    static SEEN: Mutex<Option<std::collections::HashMap<String, usize>>> = Mutex::new(None);
    if once {
        let mut seen = SEEN.lock();
        let seen = seen.get_or_insert_with(Default::default);
        if seen.contains_key(line) { return; }
        let count = seen.len();
        seen.insert(line.to_owned(), count);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(format!("@D@-{}.tsv", std::process::id())) {
        let _ = writeln!(file, "{line}");
    }
}
'''.replace('@D@',D)
def graph(names,graph,compiled,stores):
    return '''
        {
            let names: Vec<&str> = @N@;
            let mut line = format!("G\\t{} passes\\tculled {:?}", names.len(), (0..names.len()).filter(|place| !@C@.order.contains(place)).map(|place| names[place]).collect::<Vec<_>>());
            for (at, place) in @C@.order.iter().enumerate() {
                let pass = &@G@.passes[*place];
                let targets: Vec<String> = pass.accesses.iter().filter(|access| matches!(access.kind, super::render_graph_compile::GraphAccessKind::ColorTarget { .. } | super::render_graph_compile::GraphAccessKind::DepthTarget { .. })).map(|access| format!("r{}:{:?}", access.resource, access.kind)).collect();
                let barriers = format!("{:?}", @C@.barriers_before[at]);
                line.push_str(&format!("\\n  {at} #{place} {} {:?} starts {:?} targets {targets:?} barriers {}", names[*place], pass.kind, @C@.attachment_starts[at], barriers.matches("resource").count().max(barriers.matches("image:").count())));
            }
            @S@
            super::log_for_the_gpu_time_question(&line, true);
        }
'''.replace('@N@',names).replace('@G@',graph).replace('@C@',compiled).replace('@S@',stores)
if os.path.exists(G+'pass_list_planned.rs') and 'compiles_kept' in open(G+'pass_list_planned.rs').read():
    p=G+'pass_list_planned.rs'; s=open(p).read()
    a='        counter.fetch_add(1, Ordering::Relaxed);\n'; assert s.count(a)==1
    s=s.replace(a,a+'        if let Ok(found) = &found'+graph('passes.iter().filter(|named| named.pass.kind_to_the_graph().is_some()).map(|named| named.name.as_str()).collect()','graph.graph','found.compiled','for scope in &found.compiled.rendering_scopes { line.push_str(&format!("\\n  scope {:?} stores {:?}", scope.passes, scope.stores)); }'))
    open(p,'w').write(s)
    p=G+'pass_lists_in_flight/gpu_times_of_a_pass_list.rs'; s=open(p).read()
    a='    ) -> Self {\n        Self {\n'; assert s.count(a)==1
    s=s.replace(a,'    ) -> Self {\n        let read = Self {\n')
    b='            gpu_execution: recorder.gpu_time_of_the_latest_submission(),\n        }\n'; assert s.count(b)==1
    s=s.replace(b,b.rstrip()+';\n        super::super::log_for_the_gpu_time_question(&format!("T\\t{:?}\\t{}", read.gpu_execution, read.gpu_time_of_each_pass.iter().flatten().map(|timed| format!("{}#{}={:.1}", timed.name, timed.place, timed.time.as_secs_f64() * 1e6)).collect::<Vec<_>>().join(";")), false);\n        read\n')
    open(p,'w').write(s)
else:
    p=G+'pass_recording/mod.rs'; s=open(p).read()
    a='''        for ((pass, barriers), starts) in compiled
'''; assert s.count(a)==1
    s=s.replace(a,graph('passes_of_the_graph.iter().map(|(named, _)| named.name.as_str()).collect()','graph.graph','compiled','')+a)
    open(p,'w').write(s)
    p=G+'pass_lists_in_flight/mod.rs'; s=open(p).read()
    a='''    fn read_off_the_recorder(recorder: &mut RhiCommandRecorder, pass_names: &[String]) -> Self {
        Self {
'''; assert s.count(a)==1
    s=s.replace(a,a.replace('        Self {\n','        let read = Self {\n'))
    b='            gpu_execution: recorder.gpu_time_of_the_latest_submission(),\n        }\n'; assert s.count(b)==1
    s=s.replace(b,b.rstrip()+';\n        super::log_for_the_gpu_time_question(&format!("T\\t{:?}\\t{}", read.gpu_execution, read.gpu_time_of_each_pass.iter().flatten().enumerate().map(|(place, (name, time))| format!("{name}#{place}={:.1}", time.as_secs_f64() * 1e6)).collect::<Vec<_>>().join(";")), false);\n        read\n')
    open(p,'w').write(s)
p=G+'mod.rs'; s=open(p).read(); open(p,'w').write(s.rstrip('\n')+'\n'+LOG)
