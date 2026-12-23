// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project's condition as `list_open_projects` and `graph` answer it, each part apart: whether its
//! graph is loaded and whether it is healthy; and each problem a project or a node has, as a typed diagnostic naming its kind, where it applies, the runtime's words and the
//! recovery that applies.

use serde::{Deserialize, Serialize};

/// A project's load and health, and every diagnostic that explains its health.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ProjectConditionOnTheWire {
    /// Whether its graph is loaded in the runtime.
    pub load: ProjectLoadOnTheWire,
    /// Whether it is healthy.
    pub health: ProjectHealthOnTheWire,
    /// Each problem behind its health: the project's own, then each of its nodes'. Empty while it
    /// is `healthy`.
    pub diagnostics: Vec<DiagnosticOnTheWire>,
}

impl ProjectConditionOnTheWire {
    /// The condition of a healthy project with `load`.
    pub fn healthy(load: ProjectLoadOnTheWire) -> Self {
        Self {
            load,
            health: ProjectHealthOnTheWire::Healthy,
            diagnostics: Vec::new(),
        }
    }
}

/// Whether a comp's graph is loaded in the runtime. The set grows: a value a client does not
/// know reads as `not_loaded`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(extend("x-may-grow" = true)))]
#[serde(rename_all = "snake_case")]
pub enum ProjectLoadOnTheWire {
    /// A project action of its project loads it, or loads it again.
    Loading,
    /// Loaded: its graph is held in the runtime to read and edit, and it runs unless it is
    /// failed. A failed project that is loaded holds its graph from its document.
    Loaded,
    /// A project action of its project unloads it.
    Unloading,
    /// Not loaded: its project is closed, or it was never loaded or did not load. `graph` reads
    /// it from its saved document.
    // `#[serde(other)]` holds only on the last variant, so a new value goes above this one.
    #[serde(other)]
    NotLoaded,
}

/// Whether a project is healthy. The set grows: a value a client does not know reads as
/// `failed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(extend("x-may-grow" = true)))]
#[serde(rename_all = "snake_case")]
pub enum ProjectHealthOnTheWire {
    /// Nothing is wrong with it.
    Healthy,
    /// A node of it failed, keeps raising or is not ready, or its graph document holds an edit its
    /// running graph did not take.
    Degraded,
    /// It cannot run until the recovery its diagnostic names is made, or the runtime retries it.
    // `#[serde(other)]` holds only on the last variant, so a new value goes above this one.
    #[serde(other)]
    Failed,
}

/// Whether a node is healthy, as `graph` answers it. The set grows: a value a client does not
/// know reads as `failed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(extend("x-may-grow" = true)))]
#[serde(rename_all = "snake_case")]
pub enum NodeHealthOnTheWire {
    /// Nothing is wrong with it.
    Healthy,
    /// It runs, and says it is not ready yet.
    NotReady,
    /// It runs, and its `process()` or function body keeps raising, or the latest build of one of
    /// its computed values failed.
    Raising,
    /// It failed, or runs nothing.
    // `#[serde(other)]` holds only on the last variant, so a new value goes above this one.
    #[serde(other)]
    Failed,
}

/// One problem a project or a node has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct DiagnosticOnTheWire {
    /// What the problem is.
    pub kind: DiagnosticKindOnTheWire,
    /// Where it applies.
    pub place: DiagnosticPlaceOnTheWire,
    /// The runtime's words for it, never rewritten.
    pub words: String,
    /// What recovers from it.
    pub recovery: DiagnosticRecoveryOnTheWire,
}

impl DiagnosticOnTheWire {
    /// A diagnostic of `kind` at `place` in the runtime's `words`, with the recovery its kind
    /// takes.
    pub fn of(
        kind: DiagnosticKindOnTheWire,
        place: DiagnosticPlaceOnTheWire,
        words: String,
    ) -> Self {
        Self {
            kind,
            place,
            words,
            recovery: kind.recovery(),
        }
    }
}

/// What a problem is. The set grows: a kind a client does not know reads as `other`, shown by
/// its `words` and recovered by its `recovery`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(extend("x-may-grow" = true)))]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticKindOnTheWire {
    /// The project's venv could not be made from its `pyproject.toml`.
    ProjectVenvNotMade,
    /// The project's code gave no graph, or its load was refused.
    LoadRefused,
    /// A node's type is not one its project's node code describes, so the node is held as its
    /// document writes it and runs nothing.
    NodeTypeNotDescribed,
    /// A link the graph's validation refused is held as drawn and never wired.
    LinkRefused,
    /// The project was implicated in the runtime's crashes too many times in a row.
    KeepsCrashingTheRuntime,
    /// An earlier runtime recorded the project in a form this one does not load.
    RecordedByAnEarlierRuntime,
    /// A node's `process()` or function body keeps raising.
    NodeRaising,
    /// A running node says it is not ready yet.
    NodeNotReady,
    /// A link the running graph holds that could not be wired, so its reader reads nothing
    /// from it: the words say why, in the words of the end that refused it.
    LinkNotWired,
    /// A link whose two ends no longer carry types that connect, since an input choosing one
    /// end's type changed: it carries nothing until the input is changed back or the link is
    /// removed. The words name both pin types.
    LinkPinTypesDiffer,
    /// A computed value of a node written as one function has no first value yet: its first
    /// build runs, or runs again from a new input after it failed. The node runs no frame until
    /// every computed value has one.
    ComputedValueNotYetBuilt,
    /// The latest build of a computed value returned an error: the words name the value and the
    /// error, and say whether the node runs no frame, the build being its first, or runs on its
    /// previous value. It builds again once an input it read changes.
    ComputedValueBuildFailed,
    /// The latest build of a computed value panicked: the words name the value and the panic,
    /// and say whether the node runs no frame or runs on its previous value.
    ComputedValueBuildPanicked,
    /// A computed value built, and comparing it with the value it would replace panicked in the
    /// value's `PartialEq`, so the node runs on its previous value, or no frame without one.
    ComputedValueComparisonPanicked,
    /// A node that runs its own callbacks failed: its `start()` returned an error,
    /// which the words carry.
    NodeStartFailed,
    /// A node failed, saying so itself, in the words it gave.
    NodeFailedItself,
    /// A node failed: its helper process stopped answering the engine and did not
    /// exit.
    HelperProcessStoppedAnswering,
    /// A node failed: its helper process ended too many times in a row, each soon after
    /// it started, and the last time it died. The words name how often, and why it last died.
    HelperProcessKeepsDying,
    /// A node failed: its helper process ended too many times in a row, each soon after
    /// it started, and the last time the engine could not start a new one. The words name how
    /// often, and the last refusal.
    HelperProcessNotRestarted,
    /// A node failed: it paces its own callbacks, and its project's clock steps, whose
    /// steps every node runs on.
    NodePacesItselfInASteppedClock,
    /// A node failed: its `setup()` returned an error, which the words carry.
    NodeSetupRefused,
    /// A node failed: its `setup()` needs a capture device whose access the machine's
    /// person was never asked for. The words name the device.
    CaptureDeviceAccessNeverAskedFor,
    /// A node failed: an input port that takes its format from its device's stream
    /// was left with no format once its setup ended. The words name the port.
    DeviceStreamFormatNeverSettled,
    /// A node failed: it was placed in an isolation tier that gives no full access,
    /// which its in-process setup or start needs.
    NodeIsolationTierUntrusted,
    /// A shader node failed: it reads its own output back through the shader nodes it
    /// feeds, so no node evaluates their island.
    ShaderNodeInACycle,
    /// A node failed: the thread the engine runs it on panicked, in its setup, its
    /// start or a frame run on that thread. The words carry what the panic said.
    NodePanicked,
    /// A start was refused: the project's shutdown had been requested.
    ProjectShuttingDown,
    /// A start was refused: its caller held graph edits of the project open.
    GraphEditsHeldOpen,
    /// A start was refused: the engine could not give the project its GPU context.
    GpuContextNotMade,
    /// A start was refused: the project names a clock this runtime does not run. The words say
    /// which value of it.
    ProjectClockNotRunnable,
    /// A start was refused: the board the project publishes its clock on to its helpers could
    /// not be made.
    ProjectClockBoardNotMade,
    /// A start was refused: the commit compiling the comp's graph failed.
    GraphCompileFailed,
    /// A start was refused: the coordinator that steps the project's clock did not start.
    StepCoordinatorNotStarted,
    /// A node's setup or the build of one of its computed values was refused by its device,
    /// which is not attached, or no device of its kind is. The words name the device.
    DeviceMissing,
    /// A node's setup or the build of one of its computed values was refused by its device,
    /// which another holder has open. The words name the device.
    DeviceBusy,
    /// A node's setup or the build of one of its computed values was refused by its device,
    /// which this runtime is not permitted to open. The words name the device and what grants
    /// it.
    DeviceNotPermitted,
    /// A node's setup or the build of one of its computed values could not look up its device,
    /// since the system failed a read of its device list. The words name the system's failure.
    DeviceListNotRead,
    /// The runtime ended the device stream a computed value of a node held while its device still
    /// served it, since it could not carry, convert or keep up with what the device delivered. The
    /// words say what failed; the runtime opens the stream again with doubling waits.
    DeviceStreamEndedByTheRuntime,
    /// The process's GPU is lost: a node works on it, or a start was refused, or the project was
    /// shut down, for it. Nothing in this runtime makes it again. The words name the GPU.
    GpuLost,
    /// A problem of a kind this client does not know; the runtime never sends it. Its `words`
    /// say what it is, and its `recovery` what recovers from it.
    // `#[serde(other)]` holds only on the last variant, so a new kind goes above this one.
    #[serde(other)]
    Other,
}

impl DiagnosticKindOnTheWire {
    /// The recovery a problem of this kind takes.
    pub const fn recovery(self) -> DiagnosticRecoveryOnTheWire {
        match self {
            Self::ProjectVenvNotMade => DiagnosticRecoveryOnTheWire::FixTheDependencies,
            Self::LoadRefused
            | Self::NodeTypeNotDescribed
            | Self::NodeRaising
            | Self::ComputedValueBuildPanicked
            | Self::ComputedValueComparisonPanicked
            | Self::NodePanicked
            | Self::ProjectClockNotRunnable => DiagnosticRecoveryOnTheWire::FixTheCode,
            Self::NodePacesItselfInASteppedClock
            | Self::NodeIsolationTierUntrusted
            | Self::HelperProcessKeepsDying => DiagnosticRecoveryOnTheWire::FixTheCode,
            Self::NodeStartFailed
            | Self::NodeFailedItself
            | Self::NodeSetupRefused
            | Self::DeviceStreamFormatNeverSettled => DiagnosticRecoveryOnTheWire::ChangeAnInput,
            Self::HelperProcessStoppedAnswering | Self::HelperProcessNotRestarted => {
                DiagnosticRecoveryOnTheWire::WaitWhileTheRuntimeRetries
            }
            Self::CaptureDeviceAccessNeverAskedFor => {
                DiagnosticRecoveryOnTheWire::CloseAndOpenTheProject
            }
            Self::GraphEditsHeldOpen
            | Self::GpuContextNotMade
            | Self::ProjectClockBoardNotMade
            | Self::GraphCompileFailed
            | Self::StepCoordinatorNotStarted => DiagnosticRecoveryOnTheWire::WaitForTheStart,
            Self::DeviceMissing
            | Self::DeviceBusy
            | Self::DeviceNotPermitted
            | Self::DeviceListNotRead
            | Self::DeviceStreamEndedByTheRuntime => {
                DiagnosticRecoveryOnTheWire::WaitWhileTheRuntimeRetries
            }
            Self::LinkRefused
            | Self::LinkNotWired
            | Self::LinkPinTypesDiffer
            | Self::ShaderNodeInACycle => DiagnosticRecoveryOnTheWire::FixTheLink,
            Self::KeepsCrashingTheRuntime | Self::ProjectShuttingDown | Self::Other => {
                DiagnosticRecoveryOnTheWire::RetryTheLoad
            }
            Self::RecordedByAnEarlierRuntime => DiagnosticRecoveryOnTheWire::RemoveTheProject,
            Self::GpuLost => DiagnosticRecoveryOnTheWire::RestartTheRuntime,
            Self::NodeNotReady | Self::ComputedValueNotYetBuilt => {
                DiagnosticRecoveryOnTheWire::WaitForTheNode
            }
            Self::ComputedValueBuildFailed => {
                DiagnosticRecoveryOnTheWire::ChangeAnInputTheBuildRead
            }
        }
    }
}

/// What recovers from a problem. The set grows: a recovery a client does not know reads as
/// `retry_the_load`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(extend("x-may-grow" = true)))]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticRecoveryOnTheWire {
    /// Fix the code the words name; a saved node file reloads it, and `reload_project` retries
    /// the project.
    FixTheCode,
    /// Fix the project's dependencies in its `pyproject.toml`, then `reload_project`.
    FixTheDependencies,
    /// Remove or reconnect the link the place names.
    FixTheLink,
    /// Forget the project with `remove_project` of the project directory its record names; this
    /// runtime never loads it. A record that names no project directory is not reached that way.
    RemoveTheProject,
    /// Nothing: the node reports itself ready once it is.
    WaitForTheNode,
    /// Set or wire a new value on an input the failed build read, or fix the code the words
    /// name; the build runs again from the new value.
    ChangeAnInputTheBuildRead,
    /// Set or wire a new value on an input of the failed node the place names, change a link of
    /// it, or fix its code: the runtime makes that node anew in place from the change, while the
    /// rest of its project runs.
    ChangeAnInput,
    /// Nothing: the cause lies outside the graph, and the runtime tries again by itself, waiting
    /// twice as long after each failure, while the rest of its project runs: it makes the failed
    /// node the place names anew in place, or builds again the computed value of it a device
    /// refused. A change of an input or a link of the node tries again at once.
    WaitWhileTheRuntimeRetries,
    /// Close the project with `close_project` and open it again with `open_project`: an open
    /// asks the machine's person for the capture device's access, which a project re-loaded on
    /// the runtime's own never asks for.
    CloseAndOpenTheProject,
    /// Nothing: the project stays loaded, its graph there to read and edit, and the runtime starts
    /// it again by itself, after waits that double up to half a minute and at once on each edit
    /// of it, from the graph it holds then. An edit that removes what the words name starts it.
    WaitForTheStart,
    /// Stop the runtime and start it again: what failed is the process's own, so neither an edit
    /// nor a load of the project in this runtime recovers it. The next start loads each open
    /// project again.
    RestartTheRuntime,
    /// Load the project again with `reload_project` of its project.
    // `#[serde(other)]` holds only on the last variant, so a new recovery goes above this one.
    #[serde(other)]
    RetryTheLoad,
}

/// Where a problem applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum DiagnosticPlaceOnTheWire {
    /// The open project as a whole.
    Project,
    /// One comp of an open project, as a whole.
    Comp {
        /// The comp's name, as its project places it.
        comp: String,
    },
    /// One node of the project.
    Node {
        /// The node's id, as `graph` lists it.
        node_id: String,
        /// The node's name: its label, not its identity; in an open project, its own name in
        /// the comp it runs in.
        node_name: String,
        /// The comp the node runs in, by the name its project places it under; absent for a
        /// node of no comp.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        comp: Option<String>,
    },
    /// One link of the comp's graph, by the node names and ports its document draws it
    /// between.
    Link {
        /// The name of the node the link leaves.
        from_node: String,
        /// The output port the link leaves.
        from_port: String,
        /// The name of the node the link enters.
        to_node: String,
        /// The input port the link enters.
        to_port: String,
        /// The comp the link runs in, by the name its project places it under, both its nodes
        /// named in it; absent for a link of no comp.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        comp: Option<String>,
    },
}
