# stimers.py <tree>: temporary per-tick timers for the stress benchmark; restored with git checkout
import sys,os
T=sys.argv[1].rstrip('/'); R=T+'/runtime/streamlib-engine/src/'; name=os.path.basename(T); new=name!='tat-1095-main'
G=R+'core/context/gpu_context/'
def E(p,*prs):
    s=open(p).read()
    for a,b in prs:
        assert s.count(a)==1,(p,s.count(a),a); s=s.replace(a,b)
    open(p,'w').write(s)
def t(n): return 'let _t = crate::tat_timers::T::of("%s");'%n
E(R+'lib.rs',('pub mod core;','''pub mod tat_timers {
    use std::{cell::RefCell, collections::BTreeMap, io::Write as _, sync::Mutex, time::Instant};
    type Totals = Vec<(&'static str, u64, u32)>;
    thread_local! { static TICK: RefCell<Option<Totals>> = const { RefCell::new(None) }; }
    static TICKS: Mutex<Option<(Instant, Vec<Totals>)>> = Mutex::new(None);
    fn add(name: &'static str, ns: u64, times: u32) {
        TICK.with_borrow_mut(|tick| {
            if let Some(tick) = tick {
                match tick.iter_mut().find(|(noted, ..)| *noted == name) {
                    Some(noted) => { noted.1 += ns; noted.2 += times; }
                    None => tick.push((name, ns, times)),
                }
            }
        });
    }
    pub fn count(name: &'static str, times: usize) { add(name, 0, times as u32); }
    pub struct T(&'static str, Instant);
    impl T { pub fn of(name: &'static str) -> Self { Self(name, Instant::now()) } }
    impl Drop for T { fn drop(&mut self) { add(self.0, self.1.elapsed().as_nanos() as u64, 1); } }
    pub struct Tick(Instant);
    impl Tick {
        pub fn begun() -> Self { TICK.with_borrow_mut(|tick| *tick = Some(Vec::with_capacity(40))); Self(Instant::now()) }
    }
    impl Drop for Tick {
        fn drop(&mut self) {
            add("0-whole-tick", self.0.elapsed().as_nanos() as u64, 1);
            let Some(tick) = TICK.with_borrow_mut(Option::take) else { return };
            let mut ticks = TICKS.lock().unwrap();
            let (since, held) = ticks.get_or_insert_with(|| (Instant::now(), Vec::new()));
            held.push(tick);
            if since.elapsed().as_secs() < 3 { return; }
            let held = std::mem::take(held);
            *since = Instant::now();
            drop(ticks);
            std::thread::spawn(move || write(held));
        }
    }
    fn write(ticks: Vec<Totals>) {
        let n = ticks.len();
        let mut by_name: BTreeMap<&str, (Vec<u64>, u64)> = BTreeMap::new();
        for (name, ns, times) in ticks.into_iter().flatten() {
            let noted = by_name.entry(name).or_default();
            noted.0.push(ns);
            noted.1 += u64::from(times);
        }
        let path = format!("@DIR@/@NAME@-{}.tsv", std::process::id());
        let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) else { return };
        let mut out = String::new();
        for (name, (mut ns, times)) in by_name {
            ns.sort();
            let mean = ns.iter().sum::<u64>() as f64 / n as f64 / 1000.0;
            out += &format!("{n}\\t{name}\\t{:.1}\\t{mean:.1}\\t{:.1}\\n", ns[ns.len() / 2] as f64 / 1000.0, times as f64 / n as f64);
        }
        out += "\\n";
        let _ = file.write_all(out.as_bytes());
    }
}
pub mod core;'''.replace('@DIR@',os.path.expanduser('~/worktrees/scratch/tat-1095/ticks')).replace('@NAME@',name)))
L=R+'core/compiler/compiler_ops/subprocess_escalate/pass_lists/linux_and_macos.rs'
E(L,
 ('    let mut tick_in_flight =\n        TickInFlight::following(sandbox, registry, resolved, tick.extent_to_follow)?;','    let _tick = crate::tat_timers::Tick::begun();\n    let mut tick_in_flight =\n        TickInFlight::following(sandbox, registry, resolved, tick.extent_to_follow)?;'),
 ('    refuse_values_the_passes_do_not_take(resolved, &tick)?;\n    let host_gpu_context = sandbox.host_inner();\n    registry.read_the_completion_of_each_pass_list_handed_off(host_gpu_context)?;','    refuse_values_the_passes_do_not_take(resolved, &tick)?;\n    let host_gpu_context = sandbox.host_inner();\n    let t = crate::tat_timers::T::of("a-completions-read-and-dropped");\n    registry.read_the_completion_of_each_pass_list_handed_off(host_gpu_context)?;\n    drop(t);'),
 ('    let resolution_started = std::time::Instant::now();\n    let mut resources = match resolve_the_resources_of_a_list(','    let resolution_started = std::time::Instant::now();\n    let t = crate::tat_timers::T::of("b-resolve-and-declare");\n    let mut resources = match resolve_the_resources_of_a_list('),
 ('    let passes = host_gpu_context.lower_the_pass_list(&bound)?;\n','    drop(t);\n    let t = crate::tat_timers::T::of("c-lower");\n    let passes = host_gpu_context.lower_the_pass_list(&bound)?;\n    drop(t);\n    crate::tat_timers::count("n-passes", passes.len());\n    let t = crate::tat_timers::T::of("d-record-and-submit");\n'),
 ('    if let Some(submission) = in_flight.submission() {\n        if let Some(frame_reservation)','    drop(t);\n    let _after = crate::tat_timers::T::of("e-after-the-submit");\n    if let Some(submission) = in_flight.submission() {\n        if let Some(frame_reservation)'))
rec='RecordedPassList::record(recorder, passes, &slots, &HashMap::new())?' if new else 'PassRecorder::record(recorder, passes, &slots)?'
E(G+'pass_list_submission.rs',
 ('        recorder.begin()?;\n        let (mut latest_submissions','        let t = crate::tat_timers::T::of("d1-begin");\n        recorder.begin()?;\n        drop(t);\n        let mut waiting = Some(crate::tat_timers::T::of("d2-wait-lock-and-slots"));\n        let (mut latest_submissions'),
 ('                let recorded = '+rec+';','                drop(waiting.take());\n                let t = crate::tat_timers::T::of("d3-record");\n                let recorded = '+rec+';\n                drop(t);'),
 ('        self.submit_the_recorded_pass_list(recorder, passes, &writes.completions_signaled)?;\n','        let t = crate::tat_timers::T::of("d5-queue-submit");\n        self.submit_the_recorded_pass_list(recorder, passes, &writes.completions_signaled)?;\n        drop(t);\n        let t = crate::tat_timers::T::of("d6-note-and-publish");\n'),
 ('        Ok(PassListSubmitted { submitting, writes })','        drop(t);\n        let t = crate::tat_timers::T::of("d7-drop-the-recorded");\n        drop(recorded);\n        drop(t);\n        Ok(PassListSubmitted { submitting, writes })'))
if new:
    P=G+'pass_lists_submitted_together.rs'; again='still_holds_after(&states_the_lists_before_leave)'; fn='record_again_each_list_whose_barriers_no_longer_hold'
else:
    P=G+'pass_lists_submitted_together.rs'; again='found_each_image_as_it_is_now(&layouts_the_lists_before_leave)'; fn='record_again_each_list_recorded_before_its_layouts_moved'
E(P,
 ('        self.%s(&mut locked, &mut lists);'%fn,'        let t = crate::tat_timers::T::of("d4-check-again-at-submit");\n        self.%s(&mut locked, &mut lists);\n        drop(t);'%fn),
 ('match record_to_submit_with_others(&mut recorder, passes, &slots, &HashMap::new()) {','let t = crate::tat_timers::T::of("d3-record");\n            let recorded_now = record_to_submit_with_others(&mut recorder, passes, &slots, &HashMap::new());\n            drop(t);\n            match recorded_now {'),
 ('                match record_to_submit_with_others(\n                    &mut recorded.recorder,','                crate::tat_timers::count("n-recorded-again", 1);\n                match record_to_submit_with_others(\n                    &mut recorded.recorder,'))
if new:
    E(G+'pass_lowering/mod.rs',('                            accesses: the_accesses_of(bound, pass)?,','                            accesses: { %s the_accesses_of(bound, pass)? },'%t('c1-accesses-of')))
    E(G+'pass_recording.rs',
     ('        let graph =\n            RenderGraphOfAPassList::of_the_lowered_passes','        let t = crate::tat_timers::T::of("d3a-build-graph");\n        let graph =\n            RenderGraphOfAPassList::of_the_lowered_passes'),
     ('        // The exports a list leaves for its readers close','        drop(t);\n        // The exports a list leaves for its readers close'),
     ('        let compiled = compile_the_render_graph(&graph.graph).map_err(','        crate::tat_timers::count("n-resources", graph.graph.resources.len());\n        crate::tat_timers::count("n-accesses", graph.graph.passes.iter().map(|p| p.accesses.len()).sum());\n        crate::tat_timers::count("n-subresources-reached", graph.graph.passes.iter().flat_map(|p| &p.accesses).map(|a| a.levels.len() * a.layers.len()).sum());\n        let t = crate::tat_timers::T::of("d3b-compile");\n        let compiled = compile_the_render_graph(&graph.graph).map_err('),
     ('        for ((pass, barriers), starts) in compiled\n','        drop(t);\n        crate::tat_timers::count("n-barriers", compiled.barriers_before.iter().map(|b| b.images.len() + b.buffers.len()).sum());\n        let t = crate::tat_timers::T::of("d3c-record-passes");\n        for ((pass, barriers), starts) in compiled\n'),
     ('        Ok(Self { graph, compiled })','        drop(t);\n        Ok(Self { graph, compiled })'),
     ('        let Ok(compiled_now) = compile_the_render_graph(&self.graph.graph) else {','        let t = crate::tat_timers::T::of("d4a-compile-again");\n        let compiled_now = compile_the_render_graph(&self.graph.graph);\n        drop(t);\n        let Ok(compiled_now) = compiled_now else {'))
    E(R+'vulkan/rhi/command_recording_and_sync/vulkan_command_recorder/command_recorder_barrier_batches.rs',
     ('        self.expect_recording("record_barrier_batch")?;','        %s\n        self.expect_recording("record_barrier_batch")?;'%t('d3d-barrier-commands')))
E(G+'pass_lists_in_flight/mod.rs',('        self.let_go_of_pass_list_holds_whose_submission_completed();\n        let started = Instant::now();\n        if passes.is_empty() {\n            return Ok(self.pass_list_in_flight(passes, started, None));','        let t = crate::tat_timers::T::of("d0-let-go-of-holds");\n        self.let_go_of_pass_list_holds_whose_submission_completed();\n        drop(t);\n        let started = Instant::now();\n        if passes.is_empty() {\n            return Ok(self.pass_list_in_flight(passes, started, None));'))
if not new:
    for p in ('command_recording_and_sync/vulkan_command_recorder/command_recorder_barriers_and_layout_transitions.rs','kernels/vulkan_graphics_kernel/offscreen_drawing.rs'):
        p=R+'vulkan/rhi/'+p; s=open(p).read(); n=0
        for a in ('            self.device.cmd_pipeline_barrier2(self.command_buffer, &dep);','            self.device.cmd_pipeline_barrier2(command_buffer, &dep);'):
            n+=s.count(a); s=s.replace(a,'            %s\n            crate::tat_timers::count("n-barriers", 1);\n'%t('d3d-barrier-commands')+a)
        assert n,p; open(p,'w').write(s)
if new:
    E(G+'render_graph_compile/mod.rs',
     ('    let mut states: Vec<Vec<SubresourceState>> = graph\n','    let t = crate::tat_timers::T::of("x1-state-of-every-subresource");\n    crate::tat_timers::count("n-compiles", 1);\n    crate::tat_timers::count("n-subresources", graph.resources.iter().map(|r| r.subresource_count()).sum());\n    let mut states: Vec<Vec<SubresourceState>> = graph\n'),
     ('    let mut barriers_before = Vec::with_capacity(order.len());\n','    drop(t);\n    let mut barriers_before = Vec::with_capacity(order.len());\n'),
     ('        refuse_what_nothing_wrote(graph, pass, &written).map_err(refused)?;\n        attachment_starts.push(how_each_target_starts(graph, pass, &written));\n        let needs = what_each_subresource_needs(graph, pass).map_err(refused)?;\n',
      '        let t = crate::tat_timers::T::of("x2-refusals-and-target-starts");\n        refuse_what_nothing_wrote(graph, pass, &written).map_err(refused)?;\n        attachment_starts.push(how_each_target_starts(graph, pass, &written));\n        drop(t);\n        let t = crate::tat_timers::T::of("x3-needs-map-of-each-pass");\n        let needs = what_each_subresource_needs(graph, pass).map_err(refused)?;\n        drop(t);\n        crate::tat_timers::count("n-needs", needs.len());\n        let t = crate::tat_timers::T::of("x4-barrier-planning");\n'),
     ('        barriers_before.push(batch.planned());\n','        barriers_before.push(batch.planned());\n        drop(needs);\n        drop(t);\n'),
     ('    let closing_barriers = close_the_graph(','    let t = crate::tat_timers::T::of("x5-closing-and-states-left");\n    let closing_barriers = close_the_graph('),
     ('    Ok(CompiledRenderGraph {\n        order: order.to_vec(),','    drop(t);\n    Ok(CompiledRenderGraph {\n        order: order.to_vec(),'))
