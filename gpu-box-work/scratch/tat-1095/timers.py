# timers.py <tree>: temporary timers for the tick answer; the caller restores with git checkout
import sys,os
R=sys.argv[1]+'/runtime/streamlib-engine/src/'; name=os.path.basename(sys.argv[1].rstrip('/')); b=name=='tat-1095'; new=name=='tat-1095-a'
G=R+'core/context/gpu_context/'
def E(p,*prs):
    s=open(p).read()
    for a,b in prs:
        assert s.count(a)==1,(p,s.count(a),a); s=s.replace(a,b)
    open(p,'w').write(s)
E(R+'lib.rs',('pub mod core;','''pub mod tat_timers {
    use std::{collections::BTreeMap, sync::Mutex, time::Instant};
    static T: Mutex<BTreeMap<&'static str, Vec<u64>>> = Mutex::new(BTreeMap::new());
    pub fn add(name: &'static str, since: Instant) {
        let ns = since.elapsed().as_nanos() as u64;
        T.lock().unwrap().entry(name).or_default().push(ns);
    }
    pub fn print(label: &str) {
        for (name, mut ns) in std::mem::take(&mut *T.lock().unwrap()) {
            ns.sort();
            let at = |q: f64| ns[((ns.len() - 1) as f64 * q) as usize] / 100;
            eprintln!("TIMER {label} {name} n={} median_us={}.{} p95_us={}.{}", ns.len(), at(0.5) / 10, at(0.5) % 10, at(0.95) / 10, at(0.95) % 10);
        }
    }
}
pub mod core;'''))
E(R+'core/compiler/compiler_ops/subprocess_escalate/graphics/tests/frame_program_ticks_on_and_off_the_beat_measured_tests.rs',
 ('            let waits = &measured.sorted_waits;\n','            let waits = &measured.sorted_waits;\n            crate::tat_timers::print(if members_on_the_beat { "on" } else { "off" });\n'))
if b:
    E(G+'pass_list_submission.rs',
     ('        let planned = self.plan_the_passes(passes, compiles_kept);\n','        let planning = std::time::Instant::now();\n        let planned = self.plan_the_passes(passes, compiles_kept);\n        crate::tat_timers::add("0-plan-before-the-lock", planning);\n'),
     ('        recorder.begin()?;\n        let (mut latest_submissions','        recorder.begin()?;\n        let waiting = std::time::Instant::now();\n        let mut locked_at = waiting;\n        let (mut latest_submissions'),
     ('            .and_then(|(locked, slots)| {\n','            .and_then(|(locked, slots)| {\n                crate::tat_timers::add("1-wait-for-lock-and-slots", waiting);\n                locked_at = std::time::Instant::now();\n'),
     ('                planned.record(recorder, passes, &slots)?;\n','                crate::tat_timers::add("2d-recheck-under-lock", locked_at);\n                let t = std::time::Instant::now();\n                planned.record(recorder, passes, &slots)?;\n                crate::tat_timers::add("2c-record-passes", t);\n                crate::tat_timers::add("2-record-under-lock", locked_at);\n'),
     ('        self.submit_the_recorded_pass_list(recorder, passes, &writes.completions_signaled)?;\n','        let at_submit = std::time::Instant::now();\n        self.submit_the_recorded_pass_list(recorder, passes, &writes.completions_signaled)?;\n        crate::tat_timers::add("3-queue-submit", at_submit);\n'),
     ('        Ok(PassListSubmitted {\n            submitting,','        crate::tat_timers::add("4-lock-held", locked_at);\n        Ok(PassListSubmitted {\n            submitting,'))
    E(G+'pass_list_planned.rs',
     ('        let graph = RenderGraphOfAPassList::of_the_lowered_passes(passes)?;\n','        let t = std::time::Instant::now();\n        let graph = RenderGraphOfAPassList::of_the_lowered_passes(passes)?;\n        crate::tat_timers::add("2a-build-graph", t);\n        let t = std::time::Instant::now();\n'),
     ('        Ok(PlannedPassList {\n            graph,','        crate::tat_timers::add("2b-compile", t);\n        Ok(PlannedPassList {\n            graph,'))
else:
    rec='RecordedPassList::record(recorder, passes, &slots, &HashMap::new())?' if new else 'PassRecorder::record(recorder, passes, &slots)?'
    E(G+'pass_list_submission.rs',
     ('        recorder.begin()?;\n        let (mut latest_submissions','        recorder.begin()?;\n        let waiting = std::time::Instant::now();\n        let mut locked_at = waiting;\n        let (mut latest_submissions'),
     ('            .and_then(|(locked, slots)| {\n','            .and_then(|(locked, slots)| {\n                crate::tat_timers::add("1-wait-for-lock-and-slots", waiting);\n                locked_at = std::time::Instant::now();\n'),
     ('let recorded = '+rec+';','let recorded = '+rec+';\n                crate::tat_timers::add("2-record-under-lock", locked_at);'),
     ('        self.submit_the_recorded_pass_list(recorder, passes, &writes.completions_signaled)?;\n','        let at_submit = std::time::Instant::now();\n        self.submit_the_recorded_pass_list(recorder, passes, &writes.completions_signaled)?;\n        crate::tat_timers::add("3-queue-submit", at_submit);\n'),
     ('        Ok(PassListSubmitted { submitting, writes })','        crate::tat_timers::add("4-lock-held", locked_at);\n        Ok(PassListSubmitted { submitting, writes })'))
call='passes, compiles_kept' if b else 'passes'
E(G+'pass_lists_in_flight/mod.rs',
 ('        let mut recorder = self.an_idle_pass_list_recorder()?;\n        match self.record_and_submit_the_passes(&mut recorder, '+call+') {\n            Ok(submitted) => {\n','        let mut recorder = self.an_idle_pass_list_recorder()?;\n        match self.record_and_submit_the_passes(&mut recorder, '+call+') {\n            Ok(submitted) => {\n                crate::tat_timers::add("5-submit-the-lowered-passes", started);\n'))
if new:
    E(G+'pass_recording.rs',
     ('        let graph =\n            RenderGraphOfAPassList::of_the_lowered_passes','        let t = std::time::Instant::now();\n        let graph =\n            RenderGraphOfAPassList::of_the_lowered_passes'),
     ('        // The exports a list leaves for its readers close','        crate::tat_timers::add("2a-build-graph", t);\n        // The exports a list leaves for its readers close'),
     ('        let compiled = compile_the_render_graph(&graph.graph).map_err(','        let t = std::time::Instant::now();\n        let compiled = compile_the_render_graph(&graph.graph).map_err('),
     ('        for ((pass, barriers), starts) in compiled\n','        crate::tat_timers::add("2b-compile", t);\n        let t = std::time::Instant::now();\n        for ((pass, barriers), starts) in compiled\n'),
     ('        Ok(Self { graph, compiled })','        crate::tat_timers::add("2c-record-passes", t);\n        Ok(Self { graph, compiled })'),
     ('        let Ok(compiled_now) = compile_the_render_graph(&self.graph.graph) else {','        let t = std::time::Instant::now();\n        let compiled_now = compile_the_render_graph(&self.graph.graph);\n        crate::tat_timers::add("6-compile-again-at-submit", t);\n        let Ok(compiled_now) = compiled_now else {'))
