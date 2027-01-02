// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One edit takes a source out and puts another in its place: the sink reads the new one as soon
//! as it runs, however long the old one takes to stop, and a new source needing the old one's
//! device runs as soon as the old one let go of it.

use std::collections::HashMap;

use serde_json::json;
use streamlib_project_repository::CompGraphOperation;
use uuid::Uuid;

use super::*;
use crate::core::context::{RuntimeContextFullAccess, RuntimeContextLimitedAccess};
use crate::core::descriptors::{
    NodeClassImportPath, NodeClassShortName, NodeDescriptor, PinDeclaration, PinType,
    PortDescriptor,
};
use crate::core::error::{DeviceRefusal, WhyTheDeviceRefused};
use crate::core::execution::{ExecutionConfig, ProcessExecution};
use crate::core::nodes::{DynGeneratedNode, NODE_REGISTRY, NodeSpec};
use crate::core::runtime::RuntimeOperations;
use crate::core::{InputLinkPortRef, OutputLinkPortRef};
use crate::iceoryx2::{
    InputMailboxes, InputMailboxesInner, MessageGroupBoundary, OutputWriter, OutputWriterInner,
};

#[derive(Clone, Copy, Debug, Default)]
struct HowASourceBehaves {
    sets_up_for: Duration,
    tears_down_for: Duration,
    /// How long one run lasts once [`A_RUN_LASTS_LONG`] says so, after its message is written.
    a_long_run_lasts: Duration,
    holds_the_one_device: bool,
    /// Whether it names the device's being held as a plain error, as a socket's port in use is.
    refuses_in_plain_words: bool,
}

static BEHAVIORS: Mutex<Option<HashMap<Uuid, HowASourceBehaves>>> = Mutex::new(None);
static A_RUN_LASTS_LONG: AtomicBool = AtomicBool::new(false);
static THE_ONE_DEVICE_IS_HELD: AtomicBool = AtomicBool::new(false);
static SETUPS_REFUSED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// The source each message at the sink came from, and when it got there.
static AT_THE_SINK: Mutex<Vec<(i64, Instant)>> = Mutex::new(Vec::new());

struct SwappedSource {
    descriptor: NodeDescriptor,
    behaves: HowASourceBehaves,
    number: i64,
    output: Option<OutputWriter>,
}

impl DynGeneratedNode for SwappedSource {
    fn __generated_setup(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        if self.behaves.holds_the_one_device && THE_ONE_DEVICE_IS_HELD.swap(true, Ordering::SeqCst)
        {
            SETUPS_REFUSED.fetch_add(1, Ordering::SeqCst);
            if self.behaves.refuses_in_plain_words {
                return Err(Error::Configuration("address already in use".to_owned()));
            }
            return Err(Error::DeviceRefused(DeviceRefusal::new(
                WhyTheDeviceRefused::Busy,
                "the one device is busy",
            )));
        }
        std::thread::sleep(self.behaves.sets_up_for);
        Ok(())
    }

    fn __generated_teardown(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        std::thread::sleep(self.behaves.tears_down_for);
        if self.behaves.holds_the_one_device {
            THE_ONE_DEVICE_IS_HELD.store(false, Ordering::SeqCst);
        }
        Ok(())
    }

    fn process(&mut self, _ctx: &RuntimeContextLimitedAccess<'_>) -> Result<()> {
        if let Some(output) = &self.output {
            output.write_bytes_with_timestamp(
                "written",
                &[0xa1, b'x'],
                self.number,
                MessageGroupBoundary::StartsGroup,
            )?;
        }
        if !self.behaves.a_long_run_lasts.is_zero()
            && A_RUN_LASTS_LONG.swap(false, Ordering::SeqCst)
        {
            std::thread::sleep(self.behaves.a_long_run_lasts);
        }
        Ok(())
    }

    fn start(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        Ok(())
    }
    fn stop(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        Ok(())
    }
    fn name(&self) -> &str {
        "SwappedSource"
    }
    fn descriptor(&self) -> Option<NodeDescriptor> {
        Some(self.descriptor.clone())
    }
    fn execution_config(&self) -> ExecutionConfig {
        ExecutionConfig::new(ProcessExecution::Continuous { interval_ms: 16 })
    }
    fn has_iceoryx2_outputs(&self) -> bool {
        true
    }
    fn has_iceoryx2_inputs(&self) -> bool {
        false
    }
    fn set_iceoryx2_resources(
        &mut self,
        output_writer: Option<OutputWriter>,
        _input_mailboxes: Option<InputMailboxes>,
    ) -> Result<()> {
        self.output = output_writer;
        Ok(())
    }
    fn iceoryx2_output_writer_inner(&self) -> Option<Arc<OutputWriterInner>> {
        self.output.as_ref().and_then(OutputWriter::inner_arc)
    }
    fn iceoryx2_input_mailboxes_inner(&self) -> Option<Arc<InputMailboxesInner>> {
        None
    }
    fn to_runtime_json(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[crate::node(
    execution = reactive,
    input("read", delivery_profile = "ordered", pin_type = Texture),
)]
pub(crate) fn sink_noting_when_each_message_comes(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| {
        while let Some(message) = inputs.read_raw("read")? {
            AT_THE_SINK
                .lock()
                .push((message.timestamp_ns, Instant::now()));
        }
        Ok(())
    }
}

fn the_source_type() -> NodeClassImportPath {
    let path = NodeClassImportPath::new("a_source_swapped:SwappedSource").unwrap();
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<SinkNotingWhenEachMessageComes::Node>();
        let mut descriptor = NodeDescriptor::new(
            NodeClassShortName::new("SwappedSource").unwrap(),
            path.clone(),
            "a source an edit swaps",
        );
        descriptor.outputs = vec![PortDescriptor::new(
            "written",
            "",
            true,
            PinDeclaration::exactly(PinType::Texture {
                pixel_formats: Vec::new(),
            }),
        )];
        let described = descriptor.clone();
        static NUMBER: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
        NODE_REGISTRY
            .register_with_a_constructor_for_a_test(
                descriptor,
                Box::new(move |node| {
                    Ok(Box::new(SwappedSource {
                        descriptor: described.clone(),
                        behaves: BEHAVIORS
                            .lock()
                            .as_ref()
                            .and_then(|behaviors| behaviors.get(&node.node_uuid).copied())
                            .unwrap_or_default(),
                        number: NUMBER.fetch_add(1, Ordering::SeqCst),
                        output: None,
                    }))
                }),
            )
            .expect("register the source");
    });
    path
}

/// What the sink saw of one edit that put a source in another's place.
#[derive(Debug)]
struct WhatTheSinkSaw {
    /// The longest it went without a message once the edit began.
    longest_gap: Duration,
    messages_of_the_old_after_the_first_of_the_new: usize,
    setups_refused: usize,
}

/// Play a source that behaves as `old` into a sink, and put one that behaves as `new` in its
/// place in one edit.
fn swap_the_source(old: HowASourceBehaves, new: HowASourceBehaves) -> WhatTheSinkSaw {
    let node_type = the_source_type();
    AT_THE_SINK.lock().clear();
    A_RUN_LASTS_LONG.store(false, Ordering::SeqCst);
    THE_ONE_DEVICE_IS_HELD.store(false, Ordering::SeqCst);
    SETUPS_REFUSED.store(0, Ordering::SeqCst);
    let (old_uuid, new_uuid, sink_uuid) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    *BEHAVIORS.lock() = Some(HashMap::from([(old_uuid, old), (new_uuid, new)]));
    let async_runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, directory.path(), "swap");
    let old_id = project
        .add_node(
            NodeSpec::new(node_type.clone(), serde_json::Value::Null).with_node_uuid(old_uuid),
        )
        .expect("the old source");
    let sink_id = project
        .add_node(
            NodeSpec::new(
                SinkNotingWhenEachMessageComes::node_class_import_path(),
                serde_json::Value::Null,
            )
            .with_node_uuid(sink_uuid),
        )
        .expect("the sink");
    project
        .connect(
            OutputLinkPortRef::new(old_id, "written"),
            InputLinkPortRef::new(sink_id, "read"),
        )
        .expect("the link");
    project.start().expect("starts");
    project
        .wait_until_every_node_is_running(Duration::from_secs(30))
        .expect("runs");
    std::thread::sleep(Duration::from_millis(700));
    if !old.a_long_run_lasts.is_zero() {
        A_RUN_LASTS_LONG.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
    }

    let edited = Instant::now();
    let batch = <LoadedProjectInThisRuntime as RuntimeOperations>::open_a_graph_edit_batch(
        Arc::clone(&project),
    )
    .expect("the batch opens");
    let link = |source: Uuid| {
        json!({"source": {"node": source, "port": "written"},
               "target": {"node": sink_uuid, "port": "read"}})
    };
    for operation in [
        CompGraphOperation::AddNode {
            node: serde_json::from_value(
                json!({"id": new_uuid, "name": "new", "type": node_type.as_str()}),
            )
            .unwrap(),
            links: vec![serde_json::from_value(link(new_uuid)).unwrap()],
        },
        CompGraphOperation::RemoveNode {
            node: serde_json::from_value(
                json!({"id": old_uuid, "name": "old", "type": node_type.as_str()}),
            )
            .unwrap(),
            links: vec![serde_json::from_value(link(old_uuid)).unwrap()],
        },
    ] {
        async_runtime
            .block_on(batch.apply_a_comp_graph_operation_live(operation))
            .expect("the edit is taken");
    }
    batch.close().expect("the edit is made");
    let deadline = Instant::now() + Duration::from_secs(20);
    let old_number = AT_THE_SINK.lock()[0].0;
    while !AT_THE_SINK
        .lock()
        .iter()
        .any(|(from, _)| *from != old_number)
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(300));
    let noted = AT_THE_SINK.lock().clone();
    let longest_gap = noted
        .windows(2)
        .filter(|pair| pair[1].1 >= edited)
        .map(|pair| pair[1].1 - pair[0].1)
        .max()
        .unwrap_or_default();
    let first_new = noted.iter().position(|(from, _)| *from != old_number);
    let messages_of_the_old_after_the_first_of_the_new = first_new.map_or(0, |first| {
        noted[first..]
            .iter()
            .filter(|(from, _)| *from == old_number)
            .count()
    });
    assert!(first_new.is_some(), "the new source reached the sink");
    runner.shut_down().ok();
    WhatTheSinkSaw {
        longest_gap,
        messages_of_the_old_after_the_first_of_the_new,
        setups_refused: SETUPS_REFUSED.load(Ordering::SeqCst),
    }
}

/// How long the sink may go without a message while a source that is ready at once takes over:
/// far more than it takes, and far less than the two seconds the old source is held up for.
const TAKES_OVER_WITHIN: Duration = Duration::from_millis(1000);

/// Fail-without-fix: the edit waits for the old source's teardown before it wires the new one,
/// so the sink reads nothing for the two seconds the teardown takes.
#[test]
#[serial]
fn a_source_slow_to_tear_down_holds_up_none_of_the_source_taking_its_place() {
    let swap = swap_the_source(
        HowASourceBehaves {
            tears_down_for: Duration::from_secs(2),
            ..HowASourceBehaves::default()
        },
        HowASourceBehaves::default(),
    );
    assert!(swap.longest_gap < TAKES_OVER_WITHIN, "{swap:?}");
    assert_eq!(swap.messages_of_the_old_after_the_first_of_the_new, 0);
}

/// Fail-without-fix: closing the old source's link waits for the run it is in, two seconds long.
#[test]
#[serial]
fn a_source_in_a_long_run_holds_up_none_of_the_source_taking_its_place() {
    let swap = swap_the_source(
        HowASourceBehaves {
            a_long_run_lasts: Duration::from_secs(2),
            ..HowASourceBehaves::default()
        },
        HowASourceBehaves::default(),
    );
    assert!(swap.longest_gap < TAKES_OVER_WITHIN, "{swap:?}");
}

/// Fail-without-fix: the new source, refused the device the old one still holds, is made anew
/// only after the runtime's first wait of a second, or never, when it says so in plain words.
#[test]
#[serial]
fn a_source_taking_over_the_old_ones_device_runs_as_soon_as_the_old_one_let_go_of_it() {
    for refuses_in_plain_words in [false, true] {
        let on_the_one_device = HowASourceBehaves {
            holds_the_one_device: true,
            refuses_in_plain_words,
            ..HowASourceBehaves::default()
        };
        let swap = swap_the_source(
            HowASourceBehaves {
                tears_down_for: Duration::from_millis(200),
                ..on_the_one_device
            },
            on_the_one_device,
        );
        assert_eq!(swap.setups_refused, 1, "{swap:?}");
        assert!(swap.longest_gap < Duration::from_millis(900), "{swap:?}");
    }
}
