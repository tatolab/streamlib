// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

use crate::core::bytes_read_from_a_helper_process::BytesReadFromAHelperProcess;
use crate::core::child_process_lifetime::{
    detach_child_from_the_terminal_and_bind_its_lifetime_to_ours,
    give_the_child_no_descriptor_beyond_stdio,
};
use crate::core::compiler::compiler_ops::subprocess_bridge::{
    EscalateTransport, LifecycleCommandAnsweredByAReply, LifecycleCommandFields,
    LifecycleCommandSent, LifecycleReplyNotReceived, SubprocessBridge, lifecycle_command_fields,
    spawn_fd_line_reader,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate::shared_native_service_lease::SharedNativeServiceLeasesOfOneHelper;
use crate::core::context::{
    CAPTURE_DEVICE_ACCESS_PROMPTING_ENVIRONMENT_VARIABLE, CaptureDeviceAccessPrompting,
    GpuContextLimitedAccess, RuntimeContextFullAccess,
};
use crate::core::error::{Error, Result};
use crate::core::execution::ProcessExecution;
use crate::iceoryx2::{
    ICEORYX2_DOMAIN_ROOT_ENVIRONMENT_VARIABLE, spawn_outside_every_iceoryx2_listener_bind,
};

use super::{
    HELPER_PROCESS_STANDARD_STREAM_CLOSE_DEADLINE,
    NODE_INTERPRETER_ENTRYPOINT_ENVIRONMENT_VARIABLE,
    NODE_INTERPRETER_NODE_NAME_ENVIRONMENT_VARIABLE,
    NODE_INTERPRETER_NODE_RUN_ID_ENVIRONMENT_VARIABLE,
    NODE_INTERPRETER_NODE_UUID_ENVIRONMENT_VARIABLE,
    NODE_INTERPRETER_PROJECT_DIRECTORY_ENVIRONMENT_VARIABLE,
    NODE_INTERPRETER_PROJECT_ID_ENVIRONMENT_VARIABLE, NodeInterpreterSpawnHost,
    REGISTRATION_DEADLINE, REGISTRATION_SHUTDOWN_OBSERVATION_INTERVAL,
    SURFACE_SHARE_CHANNEL_ENVIRONMENT_VARIABLE, SurfaceShareChannelNamedToTheHelperProcess,
    lifecycle_reply_tag, node_interpreter_bootstrap_command, node_interpreter_bootstrap_path,
    refusal_of_a_helper_process_that_died_while_setting_up, refusal_of_a_setup_its_helper_answered,
    spawn_standard_error_reader_keeping_its_tail,
};

impl NodeInterpreterSpawnHost {
    /// The setup command its helper is sent, carrying `ports`, the board it writes loss counts
    /// on and the project clock it reads.
    pub(super) fn the_setup_command_to_its_helper(
        &self,
        ports: serde_json::Value,
        loss_count_board: serde_json::Value,
        project_clock_named_to_the_helper: serde_json::Value,
    ) -> LifecycleCommandFields {
        // The helper's writer keeps the last message of each, as a native node's does.
        let output_ports_keeping_their_last_message: Vec<&str> = self
            .descriptor
            .outputs
            .iter()
            .filter(|output_port| output_port.flows_as_a_value())
            .map(|output_port| output_port.name.as_str())
            .collect();
        lifecycle_command_fields([
            ("capability", serde_json::json!("full")),
            ("input_values", serde_json::json!(self.node_input_values)),
            ("node_run_id", serde_json::json!(self.node_run_id)),
            ("ports", ports),
            ("loss_count_board", loss_count_board),
            (
                "output_ports_keeping_their_last_message",
                serde_json::json!(output_ports_keeping_their_last_message),
            ),
            (
                "function_node_evaluated_at_setup",
                serde_json::json!(self.its_function_node_is_evaluated_at_setup),
            ),
            ("project_clock", project_clock_named_to_the_helper),
        ])
    }

    /// Build the command that becomes the child.
    ///
    /// Separate from the spawn so what a child inherits is assertable without
    /// starting one.
    pub(crate) fn build_helper_process_command(
        &self,
        runtime_id: &str,
        project_id: &str,
        iceoryx2_domain_root: &Path,
        surface_share_channel: Option<SurfaceShareChannelNamedToTheHelperProcess<'_>>,
        runtime_vulkan_device_uuid: Option<[u8; 16]>,
        capture_device_access_prompting: CaptureDeviceAccessPrompting,
    ) -> Result<Command> {
        let mut command = node_interpreter_bootstrap_command(
            &self.project_environment,
            &self.node_interpreter_lend_directory,
        )
        .map_err(|refusal| {
            Error::Runtime(format!(
                "[{}] could not start its node interpreter: {refusal}",
                self.node_display_name
            ))
        })?;
        command
            // The child never reads stdin; its fd1/fd2 are captured as
            // intercepted log pipes, and the framed protocol rides its own
            // socket so neither can corrupt it.
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env(
                NODE_INTERPRETER_ENTRYPOINT_ENVIRONMENT_VARIABLE,
                &self.node_class_import_path,
            )
            .env(
                NODE_INTERPRETER_NODE_RUN_ID_ENVIRONMENT_VARIABLE,
                &self.node_run_id,
            )
            .env("STREAMLIB_RUNTIME_ID", runtime_id)
            .env(
                NODE_INTERPRETER_NODE_NAME_ENVIRONMENT_VARIABLE,
                &self.node_display_name,
            )
            .env(NODE_INTERPRETER_PROJECT_ID_ENVIRONMENT_VARIABLE, project_id)
            .env(
                NODE_INTERPRETER_PROJECT_DIRECTORY_ENVIRONMENT_VARIABLE,
                &self.project_environment.project_directory,
            )
            .env(
                CAPTURE_DEVICE_ACCESS_PROMPTING_ENVIRONMENT_VARIABLE,
                capture_device_access_prompting.as_environment_value(),
            )
            .env(
                ICEORYX2_DOMAIN_ROOT_ENVIRONMENT_VARIABLE,
                iceoryx2_domain_root,
            );
        if let Some(surface_share_channel) = surface_share_channel {
            command.env(
                surface_share_channel.environment_variable,
                surface_share_channel.channel_name,
            );
        }
        if let Some(runtime_vulkan_device_uuid) = runtime_vulkan_device_uuid {
            streamlib_consumer_rhi::name_the_runtime_vulkan_device_to_a_spawned_process(
                &mut command,
                runtime_vulkan_device_uuid,
            );
        }
        detach_child_from_the_terminal_and_bind_its_lifetime_to_ours(&mut command);
        // Registered before `EscalateTransport::attach`, whose own `pre_exec`
        // clears `FD_CLOEXEC` on the escalate socket's child end: `pre_exec`
        // closures run in registration order, so the one descriptor a helper is
        // owed is handed back after this sweep has marked everything.
        give_the_child_no_descriptor_beyond_stdio(&mut command);
        Ok(command)
    }

    /// The mode string the child drives its own loop in.
    pub(super) fn child_execution_mode(&self) -> &'static str {
        match self.link_wiring.far_side_process_execution() {
            ProcessExecution::Reactive => "reactive",
            ProcessExecution::Continuous { .. } => "continuous",
            ProcessExecution::Manual => "manual",
        }
    }

    /// Wait until the helper holds its end of the bridge, killing it if `deadline` passes or its
    /// project shuts down first.
    ///
    /// No code of the node has run by then, so there is nothing to interrupt or tear down.
    pub(super) fn await_the_helper_process_opening_its_end(
        &mut self,
        deadline: Instant,
    ) -> Result<()> {
        loop {
            let bridge = self.bridge.as_ref().ok_or_else(|| {
                Error::Runtime("there is no helper process to wait for".to_string())
            })?;
            match bridge
                .wait_until_the_subprocess_opens_its_end(REGISTRATION_SHUTDOWN_OBSERVATION_INTERVAL)
            {
                Ok(()) => return Ok(()),
                Err(not_yet) if not_yet.kind() == std::io::ErrorKind::TimedOut => {}
                Err(it_never_will) => {
                    tracing::debug!(
                        "[{}] its helper process never opened its end: {it_never_will}",
                        self.node_display_name
                    );
                    return Err(self.refuse_the_helper_process_that_died_while_setting_up());
                }
            }
            if self
                .the_project_this_helper_belongs_to
                .shutdown_escalation
                .is_requested()
            {
                self.take_the_helper_process_group_down();
                return Err(self.refusal_of_a_setup_its_projects_shutdown_cut_short());
            }
            if Instant::now() >= deadline {
                return Err(self.refuse_the_helper_process_that_took_too_long_to_set_up());
            }
        }
    }

    fn refusal_of_a_setup_its_projects_shutdown_cut_short(&self) -> Error {
        Error::Runtime(format!(
            "[{}] its project's shutdown began while its helper process was still setting up",
            self.node_display_name,
        ))
    }

    fn refuse_the_helper_process_that_took_too_long_to_set_up(&mut self) -> Error {
        self.take_the_helper_process_group_down();
        Error::Runtime(format!(
            "[{}] its helper process did not finish setting up within {}s. The class is \
             imported from `{}` in a fresh interpreter — work that blocks at import time \
             blocks here.",
            self.node_display_name,
            REGISTRATION_DEADLINE.as_secs(),
            self.node_class_import_path,
        ))
    }

    /// Wait for the reply to `setup_sent`, killing the child if the deadline
    /// passes.
    ///
    /// An unbounded wait here is what turns a class that blocks at import time
    /// into a graph that never comes up and never says why.
    pub(super) fn await_child_registration(
        &mut self,
        setup_sent: LifecycleCommandSent,
        deadline: Instant,
    ) -> Result<()> {
        let bridge = self
            .bridge
            .as_ref()
            .ok_or_else(|| Error::Runtime("there is no helper process to wait for".to_string()))?;
        let reply = loop {
            if self
                .the_project_this_helper_belongs_to
                .shutdown_escalation
                .is_requested()
            {
                // A helper still importing when shutdown begins must not hold
                // the app for the rest of a sixty-second budget. It goes on the
                // ladder rather than taking a bare kill, because
                // the engine has any callback
                // interrupted at shutdown — `setup()` included — followed by
                // `teardown()`.
                self.stop_the_helper_process_on_the_shutdown_ladder();
                return Err(self.refusal_of_a_setup_its_projects_shutdown_cut_short());
            }
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .min(REGISTRATION_SHUTDOWN_OBSERVATION_INTERVAL);
            if Instant::now() >= deadline {
                return Err(self.refuse_the_helper_process_that_took_too_long_to_set_up());
            }
            match bridge.await_the_reply_to(setup_sent, remaining) {
                Ok(reply) => break reply,
                Err(LifecycleReplyNotReceived::DeadlinePassed { .. }) => continue,
                Err(LifecycleReplyNotReceived::HelperProcessCanNoLongerAnswer { .. }) => {
                    return Err(self.refuse_the_helper_process_that_died_while_setting_up());
                }
                Err(out_of_step) => {
                    self.take_the_helper_process_group_down();
                    return Err(Error::Runtime(format!(
                        "[{}] {out_of_step}",
                        self.node_display_name
                    )));
                }
            }
        };

        match lifecycle_reply_tag(&reply) {
            Some("ready") => {
                self.link_wiring
                    .note_how_its_far_side_ran_its_function_nodes(
                        reply.get("function_nodes_ran_compiled"),
                    );
                Ok(())
            }
            _ => {
                let refusal =
                    refusal_of_a_setup_its_helper_answered(&self.node_display_name, &reply);
                // A helper that refused its own setup is never run and never
                // torn down, so this is the only place its group goes.
                self.take_the_helper_process_group_down();
                Err(refusal)
            }
        }
    }

    /// The refusal of a child that exited before `ready`, carrying the end of
    /// what it wrote to its standard error.
    ///
    /// A helper refuses its own start — an engine build other than the
    /// parent's, a missing variable — before its log channel exists, so raw
    /// standard error is the only place its reason is written.
    pub(super) fn refuse_the_helper_process_that_died_while_setting_up(&mut self) -> Error {
        // The group first, so nothing the helper started is still holding the
        // standard-error pipe the tail below waits on — and so a refused start
        // leaves no survivor, which the engine
        // owes at every helper exit and not only at the ones that reach
        // teardown.
        self.take_the_helper_process_group_down();
        let standard_error_tail = self
            .child_standard_error_tail
            .as_ref()
            .map(|tail| {
                tail.text_once_closed_or_after(HELPER_PROCESS_STANDARD_STREAM_CLOSE_DEADLINE)
            })
            .unwrap_or_default();
        refusal_of_a_helper_process_that_died_while_setting_up(
            &self.node_display_name,
            &standard_error_tail,
        )
    }

    /// Hold every link recorded from now on behind the setup command, run
    /// `start_the_helper_process`, and give the helper up if that fails — so a
    /// link held behind a setup command that never went out is refused rather
    /// than pending for good — joining the threads of every bridge the failure
    /// tore down.
    pub(super) fn set_up_holding_every_later_link_until_the_setup_command_goes_out(
        &mut self,
        start_the_helper_process: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.link_wiring
            .hold_every_later_link_until_the_setup_command_goes_out();
        let set_up = start_the_helper_process(self);
        if set_up.is_err() {
            self.give_up_on_the_helper_process();
            self.join_the_threads_of_every_bridge_its_failed_setup_tore_down();
        }
        set_up
    }

    /// Start the child and wait for its `ready` — everything `setup` does once
    /// later links are held.
    pub(super) fn start_the_helper_process_and_await_its_registration(
        &mut self,
        ctx: &RuntimeContextFullAccess<'_>,
    ) -> Result<()> {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let surface_share_channel = Some(SurfaceShareChannelNamedToTheHelperProcess {
            environment_variable: SURFACE_SHARE_CHANNEL_ENVIRONMENT_VARIABLE,
            channel_name: ctx.surface_share_service_path().as_os_str(),
        });
        #[cfg(target_os = "macos")]
        let surface_share_mach_service_rendezvous = ctx.surface_share_mach_service_rendezvous();
        #[cfg(target_os = "macos")]
        let surface_share_channel = Some(SurfaceShareChannelNamedToTheHelperProcess {
            environment_variable: SURFACE_SHARE_CHANNEL_ENVIRONMENT_VARIABLE,
            channel_name: std::ffi::OsStr::new(
                surface_share_mach_service_rendezvous.service_name(),
            ),
        });
        // The device every surface the helper imports was exported from: an
        // OPAQUE_FD import binds only on the exporting `deviceUUID`. Read past
        // the accessors, which would mark a node that never asks for the GPU as
        // one that works on it.
        let runtime_vulkan_device_uuid = Some(
            crate::host_rhi::HostGpuDeviceExt::vulkan_device(ctx.host_base().gpu.device().as_ref())
                .physical_device_uuid(),
        );

        // Before the child exists, so its first counts have a board to land on
        // and the board outlives whatever becomes of it.
        let mut loss_count_board = self
            .link_wiring
            .create_the_loss_count_board_for_this_helper_spawn(
                ctx,
                &self.node_run_id,
                self.descriptor
                    .outputs
                    .iter()
                    .map(|output_port| output_port.name.clone())
                    .collect(),
            )
            .map_err(|board_failure| {
                Error::Runtime(format!(
                    "[{}] could not create the board its helper process writes loss counts on: \
                     {board_failure}",
                    self.node_display_name
                ))
            })?;
        if let Some(board) = self
            .link_wiring
            .helper_placed_node_loss_counts()
            .board_of_the_latest_spawn()
        {
            ctx.host_base().record_the_work_its_helper_writes_on(&board);
        }
        if let (Some(frame_interval), Some(board_named_to_the_helper)) = (
            self.frame_interval_its_helper_times_function_node_calls_against(),
            loss_count_board.as_object_mut(),
        ) {
            board_named_to_the_helper.insert(
                "function_node_frame_interval_ns".to_string(),
                serde_json::json!(frame_interval.as_nanos() as u64),
            );
        }
        let project_clock = &ctx.host_base().project_clock;
        let project_clock_named_to_the_helper = serde_json::json!({
            "mode": project_clock.spec_mode_name(),
            "board_service_name": project_clock.board_service_name_for_helpers(),
        });
        let iceoryx2_domain_root = ctx.runtime_directory().iceoryx2_domain_root();
        let mut command = self.build_helper_process_command(
            &ctx.runtime_id(),
            ctx.project_id(),
            &iceoryx2_domain_root,
            surface_share_channel,
            runtime_vulkan_device_uuid,
            ctx.capture_device_access_prompting(),
        )?;
        if let Some(node_uuid) = ctx.node_uuid() {
            command.env(
                NODE_INTERPRETER_NODE_UUID_ENVIRONMENT_VARIABLE,
                node_uuid.to_string(),
            );
        }
        self.iceoryx2_domain_root = Some(iceoryx2_domain_root);
        let mut escalate_transport = EscalateTransport::attach(&mut command)?;

        let spawned_helper_process = spawn_outside_every_iceoryx2_listener_bind(&mut command);
        let mut child = spawned_helper_process.map_err(|spawn_failure| {
            Error::Runtime(format!(
                "[{}] could not start its node interpreter `{} {}`: {spawn_failure}",
                self.node_display_name,
                self.project_environment.interpreter.display(),
                node_interpreter_bootstrap_path(&self.node_interpreter_lend_directory).display(),
            ))
        })?;
        // At once: a connect that arrives before its admission waits for it,
        // but only for a bounded while.
        #[cfg(target_os = "macos")]
        {
            self.surface_share_admission_of_the_helper_process =
                Some(surface_share_mach_service_rendezvous.admit_helper_process(child.id()));
        }
        // After the spawn, so the child is the only holder of its end and sees
        // EOF when this process lets go.
        escalate_transport.release_child_end(&child);

        tracing::info!(
            "[{}] helper process started: pid={}, entrypoint={}",
            self.node_display_name,
            child.id(),
            self.node_class_import_path,
        );
        // `pre_exec` made the child the leader of a group whose id is its pid.
        if !crate::core::runtime::register_a_helper_process_group(
            child.id() as i32,
            self.the_project_this_helper_belongs_to.project_tag,
        ) {
            tracing::warn!(
                "[{}] its helper process group could not be registered, so a third interrupt \
                 will not kill it; the kernel still kills the helper itself when the app exits",
                self.node_display_name,
            );
        }

        ctx.host_base()
            .record_what_the_process_of_its_node_uses(child.id());

        // fd1/fd2 carry anything that bypasses `tatolab.sdk.log` — a raw
        // `os.write`, a C extension's `printf`, an interpreter-level fatal —
        // and each line becomes an `intercepted` record in the unified JSONL.
        if let Some(child_stdout) = child.stdout.take() {
            spawn_fd_line_reader(child_stdout, "py-stdout", "fd1", &self.node_run_id);
        }
        if let Some(child_stderr) = child.stderr.take() {
            self.child_standard_error_tail = Some(spawn_standard_error_reader_keeping_its_tail(
                child_stderr,
                &self.node_run_id,
            ));
        }

        let bridge = self.take_the_helper_process_over_bridging_to_it(
            child,
            escalate_transport,
            // Uncounted: the helper's one-offs are counted by its escalate
            // registry, never also against this spawn host.
            GpuContextLimitedAccess::new(ctx.host_base().gpu.clone()),
            WhatAHelperPlacedNodeReaches {
                shared_native_service_leases: Arc::new(
                    SharedNativeServiceLeasesOfOneHelper::for_a_helper_of_the_project(
                        Arc::clone(ctx.host_base().shared_native_services()),
                        ctx.project_id().to_string(),
                    ),
                ),
                store_of_the_node: Some(ctx.host_base().store_of_this_node_opened_on_first_use()),
                device_frames_on_the_projects_beat: Some(ctx.device_frames_on_the_projects_beat()),
                render_submissions_of_the_node: Some(
                    crate::core::context::RenderSubmissionsOfOneNode::of_a_node_on(Arc::clone(
                        &ctx.host_base().project_clock,
                    )),
                ),
                project_clock_of_the_node: Some(Arc::clone(&ctx.host_base().project_clock)),
                works_on_the_gpu: ctx.host_base().whether_its_node_works_on_the_gpu(),
                graphics_time_of_the_node: ctx.host_base().graphics_time_of_the_node(),
                ..self.what_the_node_reaches.clone()
            },
            Some(ctx.host_base().iceoryx2_node().clone()),
        )?;

        self.bridge = Some(bridge);
        let registration_deadline = Instant::now() + REGISTRATION_DEADLINE;
        self.await_the_helper_process_opening_its_end(registration_deadline)?;
        let bridge = self
            .bridge
            .as_ref()
            .ok_or_else(|| Error::Runtime("there is no helper process to set up".to_string()))?;

        // Through the envelope, so the links it carries go out with this
        // command and every link held behind it is handed over after.
        let setup_sent = self
            .link_wiring
            .send_the_setup_command_then_hand_every_later_link_over(
                |ports| {
                    bridge.send_a_lifecycle_command_awaiting_its_reply(
                        LifecycleCommandAnsweredByAReply::Setup,
                        self.the_setup_command_to_its_helper(
                            ports,
                            loss_count_board,
                            project_clock_named_to_the_helper,
                        ),
                    )
                },
                bridge.link_delivery_to_this_subprocess(&self.node_display_name),
            );
        let setup_sent = match setup_sent {
            Ok(setup_sent) => setup_sent,
            Err(setup_command_send_failure) => {
                // The child's end is already closed: it refused its own start
                // before reading anything.
                tracing::debug!(
                    "[{}] could not send its helper process the setup command: \
                     {setup_command_send_failure}",
                    self.node_display_name
                );
                return Err(self.refuse_the_helper_process_that_died_while_setting_up());
            }
        };
        self.await_child_registration(setup_sent, registration_deadline)
    }

    /// Hold `child` as this host's helper and bridge to it over
    /// `escalate_transport`, its requests answered against `sandbox` and
    /// `what_the_node_reaches` as those of the process it runs in.
    pub(super) fn take_the_helper_process_over_bridging_to_it(
        &mut self,
        child: Child,
        escalate_transport: EscalateTransport,
        sandbox: GpuContextLimitedAccess,
        what_the_node_reaches: WhatAHelperPlacedNodeReaches,
        frame_program_channel_node: Option<crate::iceoryx2::Iceoryx2Node>,
    ) -> Result<SubprocessBridge> {
        let process_id_of_the_helper = child.id();
        self.child = Some(child);
        let escalate_transport_parent_ends = escalate_transport.into_parent_ends();
        SubprocessBridge::new(
            escalate_transport_parent_ends.bridge,
            Some(escalate_transport_parent_ends.native_escalate),
            sandbox,
            self.node_run_id.clone(),
            WhatAHelperPlacedNodeReaches {
                process_id_of_the_helper: Some(process_id_of_the_helper),
                bytes_read_from_the_helper: BytesReadFromAHelperProcess::of_the_process(
                    process_id_of_the_helper,
                ),
                ..what_the_node_reaches
            },
            frame_program_channel_node,
        )
    }
}
