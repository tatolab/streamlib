// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The render graph a retained program's ticks run: a pass whose writes
//! nothing reads left out, the rest answered for by their own places, and one
//! compile shared by every tick whose surfaces enter in the same states.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::a_retained_program_s_batches_tests::read_until_no_list_runs;
use super::retained_frame_program_under_test::{
    BLUE, BLUE_RGBA, GREEN, GREEN_RGBA, HelperDeclaringPrograms, MAGENTA_RGBA, YELLOW_RGBA, a_copy,
    a_delta_of, a_draw, a_draw_pass, a_drawn_sampled_and_copied_shape, a_fixed_square, a_program,
    a_registered_texture, a_registered_texture_of_levels, a_surface, enabled_by, paint_once,
    refusal_of,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu_sandbox;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestFrameProgramResource, EscalateRequestTextureHeldByTheEngine,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::context::{
    GpuContextLimitedAccess, PooledTextureHandle, ProjectClock, ProjectClockSpec, TextureAccessLeft,
};
use crate::core::performance_recording::tests::{
    recordings_saved_in, slices_of_the_file_at, the_show,
};
use crate::core::rhi::VulkanLayout;
use crate::core::runtime::LoadedProjectTag;
use crate::iceoryx2::{
    FrameProgramPassEnableBits, FrameProgramTickAnswered, FrameProgramTickOutcome,
    FrameProgramTickRefusal,
};
use crate::vulkan::rhi::{VulkanAccess, VulkanStage, naming_whose_work_this_thread_submits};

const SIDE: u32 = 64;

/// The place of each pass `helper` answered a GPU time for of tick 1 of a
/// program, the ticks after it `tick_again` runs carrying them.
fn passes_timed_in_the_first_tick(
    helper: &HelperDeclaringPrograms,
    first: &FrameProgramTickAnswered,
    tick_again: impl Fn(u64) -> FrameProgramTickAnswered,
) -> Vec<u16> {
    let mut carried = first.gpu_times_carried().to_vec();
    for tick in 2..=4 {
        if carried.iter().any(|time| time.tick == 1) {
            break;
        }
        read_until_no_list_runs(helper);
        carried.extend_from_slice(tick_again(tick).gpu_times_carried());
    }
    carried
        .iter()
        .filter(|time| time.tick == 1 && !time.is_of_the_whole_tick())
        .map(|time| time.pass)
        .collect()
}

/// A draw into a transient no pass samples is left out: it answers no GPU
/// time, and the pass after it answers its own under its own place.
///
/// Fail-without-fix: run the draw, and it answers a time too; name the times
/// in the order they were recorded, and the pass after it answers for it.
#[test]
fn a_pass_whose_writes_nothing_reads_answers_no_gpu_time() {
    let helper = HelperDeclaringPrograms::of_the_node("culled_pass_node");
    let _seen = a_registered_texture(&helper.sandbox, "culled-seen", SIDE);
    let kept = helper.declare_ok(a_program(
        "culled pass",
        vec![
            EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
                name: "culled-scratch".to_string(),
                shape: a_drawn_sampled_and_copied_shape(a_fixed_square(SIDE)),
            }),
            a_surface("culled-seen"),
        ],
        vec![
            a_draw_pass(a_draw(
                &helper.paint,
                0,
                None,
                Some(GREEN),
                a_fixed_square(SIDE),
            )),
            a_draw_pass(a_draw(
                &helper.paint,
                1,
                None,
                Some(BLUE),
                a_fixed_square(SIDE),
            )),
        ],
        Vec::new(),
    ));

    let first = helper.tick_ran(&a_delta_of(&kept, 1));
    let timed = passes_timed_in_the_first_tick(&helper, &first, |tick| {
        helper.tick_ran(&a_delta_of(&kept, tick))
    });

    helper.assert_every_pixel_of_is("culled-seen", BLUE_RGBA, "the pass that runs drew");
    let the_queue_writes_timestamps = helper
        .sandbox
        .host_inner()
        .create_command_recorder("culled pass timing support")
        .and_then(|mut recorder| recorder.time_each_recording_on_the_gpu(1))
        .expect("whether the queue writes timestamps");
    let expected: &[u16] = if the_queue_writes_timestamps {
        &[1]
    } else {
        &[]
    };
    assert_eq!(timed, expected, "only the pass that ran is timed");
}

/// A copy out of a surface nothing has written is refused by the first tick
/// that runs it, though a tick before left it out.
///
/// Fail-without-fix: leave the surface the culled copy names in a layout for
/// its readers, and the next tick takes it for written and copies it.
#[test]
fn a_never_written_source_a_tick_left_uncopied_is_refused_by_the_next_that_copies_it() {
    let helper = HelperDeclaringPrograms::of_the_node("uncopied_source_node");
    let [_source, _seen] = ["uncopied-source", "uncopied-seen"]
        .map(|id| a_registered_texture(&helper.sandbox, id, SIDE));
    let show_the_copy = a_draw(&helper.invert, 2, Some(1), None, a_fixed_square(SIDE));
    let kept = helper.declare_ok(a_program(
        "uncopied source",
        vec![
            a_surface("uncopied-source"),
            EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
                name: "uncopied-scratch".to_string(),
                shape: a_drawn_sampled_and_copied_shape(a_fixed_square(SIDE)),
            }),
            a_surface("uncopied-seen"),
        ],
        vec![
            a_copy(0, 1, None),
            a_draw_pass(enabled_by(show_the_copy, 0)),
        ],
        Vec::new(),
    ));

    let mut not_shown = a_delta_of(&kept, 1);
    not_shown.pass_enabled = FrameProgramPassEnableBits::NONE;
    helper.tick_ran(&not_shown);
    let shown = helper.tick(&a_delta_of(&kept, 2));

    assert_eq!(shown.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(
        refusal_of(&shown),
        Some(FrameProgramTickRefusal::RunRefused)
    );
}

/// A program inverting the registered texture `source`, painted green, into
/// the last level of the one at `seen`, ticked until a tick compiles nothing.
struct SettledProgram {
    helper: HelperDeclaringPrograms,
    kept: EscalateResponseFrameProgramRetained,
    source: String,
    seen: String,
    /// The tick to run next.
    next_tick: u64,
    _held: [PooledTextureHandle; 2],
}

impl SettledProgram {
    fn of_the_node(node: &str) -> Self {
        Self::drawing_into_the_last_of_levels(node, 1)
    }

    fn drawing_into_the_last_of_levels(node: &str, level_count: u32) -> Self {
        let helper = HelperDeclaringPrograms::of_the_node(node);
        let (source, seen) = (format!("{node}-source"), format!("{node}-seen"));
        let held = [
            a_registered_texture(&helper.sandbox, &source, SIDE),
            a_registered_texture_of_levels(&helper.sandbox, &seen, SIDE, level_count),
        ];
        paint_once(&helper, a_surface(&source), GREEN, SIDE);
        let level = level_count - 1;
        let mut invert = a_draw(
            &helper.invert,
            1,
            Some(0),
            None,
            a_fixed_square(SIDE >> level),
        );
        invert.color_targets[0].mip_level = level;
        let kept = helper.declare_ok(a_program(
            node,
            vec![a_surface(&source), a_surface(&seen)],
            vec![a_draw_pass(invert)],
            Vec::new(),
        ));
        let mut settled = Self {
            helper,
            kept,
            source,
            seen,
            next_tick: 1,
            _held: held,
        };
        while settled.compiled_and_reused_by(1).0 != 0 {
            assert!(settled.next_tick < 5, "every tick compiles its graph again");
        }
        settled
    }

    /// How many render graphs the context compiled, and how many compiles it
    /// reused, so far.
    fn compiled_and_reused(&self) -> (u64, u64) {
        let gpu = self.helper.sandbox.host_inner();
        (
            gpu.render_graph_compile_count(),
            gpu.render_graph_compiles_reused_count(),
        )
    }

    /// How many render graphs `ticks` more ticks compiled, and how many
    /// compiles they reused.
    fn compiled_and_reused_by(&mut self, ticks: u64) -> (u64, u64) {
        let before = self.compiled_and_reused();
        for tick in self.next_tick..self.next_tick + ticks {
            self.helper.tick_ran(&a_delta_of(&self.kept, tick));
        }
        self.next_tick += ticks;
        let after = self.compiled_and_reused();
        (after.0 - before.0, after.1 - before.1)
    }
}

/// Fail-without-fix: keep no compile, and each of the 30 ticks compiles.
#[test]
fn ticks_of_an_unchanged_topology_share_one_compile() {
    let mut settled = SettledProgram::of_the_node("shared_compile_node");
    assert_eq!(settled.compiled_and_reused_by(30), (0, 30));
    settled.helper.assert_every_pixel_of_is(
        &settled.seen,
        MAGENTA_RGBA,
        "the source, green, inverted",
    );
}

/// A surface painted again between two ticks enters the second as a draw left
/// it, not as the tick before did.
///
/// Fail-without-fix: match a kept compile whatever its graph's entry states,
/// and the tick samples the source behind no barrier, in the layout it was
/// drawn in.
#[test]
fn a_tick_whose_surface_was_written_since_takes_no_compile_from_before_it() {
    let mut settled = SettledProgram::of_the_node("written_since_node");
    // The first tick sampled the source as a paint left it, over a target
    // nothing had written; no tick has sampled it so over one drawn into.
    paint_once(&settled.helper, a_surface(&settled.source), BLUE, SIDE);
    assert_eq!(settled.compiled_and_reused_by(1), (1, 0));
    settled.helper.assert_every_pixel_of_is(
        &settled.seen,
        YELLOW_RGBA,
        "the source, painted blue since, inverted",
    );
}

/// A surface registered again with fewer levels is met by ticks whose compile
/// is kept: the one naming a level it no longer has is refused as it lowers,
/// before a graph is made of it or a compile looked for.
///
/// Fail-without-fix: lower the pass without asking what its texture holds,
/// and the tick compiles over a level there is none of, and panics.
#[test]
fn a_tick_naming_a_level_its_surface_no_longer_has_is_refused_with_its_compile_kept() {
    let mut settled = SettledProgram::drawing_into_the_last_of_levels("fewer_levels_node", 2);
    assert_eq!(settled.compiled_and_reused_by(1), (0, 1));
    let before = settled.compiled_and_reused();

    let _of_one_level = a_registered_texture(&settled.helper.sandbox, &settled.seen, SIDE);
    let answered = settled
        .helper
        .tick(&a_delta_of(&settled.kept, settled.next_tick));

    assert_eq!(answered.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(
        refusal_of(&answered),
        Some(FrameProgramTickRefusal::RunRefused)
    );
    assert_eq!(settled.compiled_and_reused(), before);
}

/// How long the test waits for the tick to plan its passes.
const THE_TICK_PLANS_WITHIN: Duration = Duration::from_secs(10);

/// Run tick `tick` of the program `kept` names, `touch_a_surface` run once
/// it has planned its passes and before it holds the lock lists submit under.
fn tick_touching_a_surface_once_it_is_planned(
    helper: &HelperDeclaringPrograms,
    kept: &EscalateResponseFrameProgramRetained,
    tick: u64,
    touch_a_surface: impl FnOnce(),
) {
    let gpu = helper.sandbox.host_inner();
    let planned = || gpu.render_graph_compile_count() + gpu.render_graph_compiles_reused_count();
    let before = planned();
    std::thread::scope(|threads| {
        let held_back = gpu.hold_the_lock_every_pass_list_submits_under();
        let ticking = threads.spawn(|| helper.tick_ran(&a_delta_of(kept, tick)));
        let waiting_since = Instant::now();
        while planned() == before {
            assert!(
                waiting_since.elapsed() < THE_TICK_PLANS_WITHIN,
                "the tick planned nothing before it held the lock"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        touch_a_surface();
        drop(held_back);
        ticking.join().expect("the tick ran");
    });
}

/// A tick plans its passes before it holds the lock lists submit under, so a
/// surface may be touched in between.
///
/// Fail-without-fix: record the plan as it was made before the lock, and the
/// tick compiles nothing for the state the source is in by then.
#[test]
fn a_surface_touched_between_a_tick_s_plan_and_its_submit_is_planned_for_again() {
    let settled = SettledProgram::of_the_node("planned_again_node");
    let (compiled, reused) = settled.compiled_and_reused();
    tick_touching_a_surface_once_it_is_planned(
        &settled.helper,
        &settled.kept,
        settled.next_tick,
        || {
            settled
                .helper
                .sandbox
                .host_inner()
                .note_the_access_left_on_a_registered_texture(
                    &settled.source,
                    TextureAccessLeft::written_in(
                        VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                        VulkanStage::ALL_TRANSFER,
                        VulkanAccess::TRANSFER_WRITE,
                    ),
                );
        },
    );
    assert_eq!(settled.compiled_and_reused(), (compiled + 1, reused + 1));
    settled.helper.assert_every_pixel_of_is(
        &settled.seen,
        MAGENTA_RGBA,
        "the source, green, inverted",
    );
}

/// Fail-without-fix: answer the refusal of the plan made before the lock, and
/// the tick is refused for a source written by the time it submits.
#[test]
fn a_source_written_between_a_tick_s_plan_and_its_submit_is_copied() {
    let helper = HelperDeclaringPrograms::of_the_node("written_in_time_node");
    let [_source, _seen] = ["in-time-source", "in-time-seen"]
        .map(|id| a_registered_texture(&helper.sandbox, id, SIDE));
    paint_once(&helper, a_surface("in-time-source"), GREEN, SIDE);
    let kept = helper.declare_ok(a_program(
        "written in time",
        vec![a_surface("in-time-source"), a_surface("in-time-seen")],
        vec![a_copy(0, 1, None)],
        Vec::new(),
    ));
    // Said to be written by nothing until the tick has planned its copy.
    let gpu = helper.sandbox.host_inner();
    let source = gpu
        .resolve_texture_registration_by_surface_id("in-time-source", None, SIDE, SIDE)
        .expect("the source is registered");
    let as_painted = source.access_left();
    source.note_the_access_a_write_left(TextureAccessLeft::never_written());
    tick_touching_a_surface_once_it_is_planned(&helper, &kept, 1, || {
        source.note_the_access_a_write_left(as_painted);
    });
    helper.assert_every_pixel_of_is("in-time-seen", GREEN_RGBA, "the source, painted green");
}

/// A tick of more passes than an answer has room for answers the times of as
/// many as fit, its whole time among them, and how many are left out.
///
/// Fail-without-fix: mark no more passes than a recorder's first timestamp
/// pool has room for, and the tick answers no pass's time and leaves none out.
#[test]
fn a_tick_of_more_passes_than_an_answer_times_says_how_many_are_left_out() {
    const PASSES: u32 = 70;
    let helper = HelperDeclaringPrograms::of_the_node("many_passes_node");
    let surfaces: Vec<String> = (0..PASSES).map(|pass| format!("many-{pass}")).collect();
    let _held: Vec<_> = surfaces
        .iter()
        .map(|surface| a_registered_texture(&helper.sandbox, surface, SIDE))
        .collect();
    let kept = helper.declare_ok(a_program(
        "many passes",
        surfaces.iter().map(|surface| a_surface(surface)).collect(),
        // One draw, and copies of what it drew: a kernel runs in no more
        // passes of a list than its descriptor ring has slots.
        std::iter::once(a_draw_pass(a_draw(
            &helper.paint,
            0,
            None,
            Some(GREEN),
            a_fixed_square(SIDE),
        )))
        .chain((1..PASSES).map(|destination| a_copy(0, destination, None)))
        .collect(),
        Vec::new(),
    ));
    let the_queue_writes_timestamps = helper
        .sandbox
        .host_inner()
        .create_command_recorder("many passes timing support")
        .and_then(|mut recorder| recorder.time_each_recording_on_the_gpu(1))
        .expect("whether the queue writes timestamps");
    if !the_queue_writes_timestamps {
        println!("Skipping - this queue writes no timestamps");
        return;
    }
    let mut carried = Vec::new();
    for tick in 1..=4 {
        carried.extend_from_slice(
            helper
                .tick_ran(&a_delta_of(&kept, tick))
                .gpu_times_carried(),
        );
        read_until_no_list_runs(&helper);
    }
    let of_the_first: Vec<_> = carried.iter().filter(|time| time.tick == 1).collect();
    let whole = of_the_first
        .iter()
        .find(|time| time.is_of_the_whole_tick())
        .expect("the whole tick is timed");
    let passes_timed = of_the_first.len() - 1;
    assert!(passes_timed >= 60, "{passes_timed} passes timed");
    assert_eq!(passes_timed as u32 + whole.passes_left_out, PASSES);
}

/// While the project is recorded, each pass of a tick is in the recording under the node and the
/// tick that submitted it, by its place where its program left it unnamed.
#[test]
fn each_pass_of_a_tick_is_in_a_recording_of_its_project() {
    const NODE: &str = "recorded_pass_node";
    let directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().expect("a directory");
    let recordings = recordings_saved_in(directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    recorder.row_of_the_node(&NODE.into(), None, "painter");
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::real()));
    recorder.tell_the_helpers_reading(&project_clock);
    let gpu = a_gpu_sandbox().host_inner().view_for_one_loaded_project(
        LoadedProjectTag::numbered_for_a_test(1),
        None,
        directory.path(),
        recorder,
    );
    let helper = HelperDeclaringPrograms::of_the_node_over(NODE, GpuContextLimitedAccess::new(gpu));
    let _seen = a_registered_texture(&helper.sandbox, "recorded-seen", SIDE);
    let kept = helper.declare_ok(a_program(
        "recorded pass",
        vec![a_surface("recorded-seen")],
        vec![a_draw_pass(a_draw(
            &helper.paint,
            0,
            None,
            Some(GREEN),
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ));
    let run_the_tick = |tick: u64| {
        naming_whose_work_this_thread_submits(
            helper
                .sandbox
                .host_inner()
                .recorder_of_its_project_while_recorded(),
            || vec![(NODE.to_owned(), Some(tick as i64))],
            || helper.tick_ran(&a_delta_of(&kept, tick)),
        )
    };

    run_the_tick(1);
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, |_| None)
        .expect("a recording starts");
    let make_a_kernel = || {
        naming_whose_work_this_thread_submits(
            helper
                .sandbox
                .host_inner()
                .recorder_of_its_project_while_recorded(),
            || vec![(NODE.to_owned(), None)],
            || helper.a_paint_kernel_whose_ring_holds(3),
        )
    };
    assert_eq!(
        make_a_kernel(),
        make_a_kernel(),
        "the second use makes none"
    );
    run_the_tick(2);
    read_until_no_list_runs(&helper);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .expect("the recording is saved");

    let the_card_tells_when_a_pass_ran = {
        let mut recorder = helper
            .sandbox
            .host_inner()
            .create_command_recorder("clock support")
            .expect("a recorder");
        recorder.time_each_recording_on_the_gpu(1).expect("timing");
        recorder.begin().expect("begin");
        recorder.submit().expect("submit");
        recorder.wait_for_completion().expect("wait");
        recorder
            .host_inner()
            .start_and_marks_of_the_latest_submission_on_the_machines_clock()
            .is_some()
    };
    let slices = slices_of_the_file_at(&saved.path);
    let on_the_track = |name: &str| {
        slices
            .iter()
            .filter(|slice| slice.track_name == name)
            .collect::<Vec<_>>()
    };
    let compiles = on_the_track("shader compiles");
    let compiled: std::collections::BTreeSet<_> =
        compiles.iter().map(|compile| &compile.name).collect();
    assert!(!compiles.is_empty(), "the kernel's shader compile is in it");
    assert_eq!(compiled.len(), compiles.len(), "each once: {compiles:?}");
    assert_eq!(
        on_the_track("submissions")
            .iter()
            .filter(|submission| submission.fact("tick") == Some("2"))
            .count(),
        1,
        "the tick's one submission names it"
    );
    let frames_in_flight = on_the_track("frames in flight");
    assert_eq!(frames_in_flight.len(), 1, "{frames_in_flight:?}");
    assert!(["0", "1"].contains(&frames_in_flight[0].name.as_str()));
    let passes: Vec<_> = slices
        .iter()
        .filter(|slice| slice.track_name == "graphics card")
        .collect();
    assert_eq!(
        passes.len(),
        usize::from(the_card_tells_when_a_pass_ran),
        "the tick before the recording is not in it: {passes:?}"
    );
    for pass in passes {
        assert_eq!(pass.under_the_track.as_deref(), Some("painter"));
        assert_eq!(pass.fact("tick"), Some("2"));
        assert_eq!(pass.name, "pass 1", "the program left its one pass unnamed");
    }
}
