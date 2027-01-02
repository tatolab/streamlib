// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A viewer opened on a shader node fused into the last of a playing chain has the shaders both
//! run from then on compiled before it takes their place.

use std::sync::atomic::AtomicUsize;

use super::*;
use crate::core::compiler::compiler_ops::shader_node_island::how_many_kernels_were_prepared_for_the_viewers_of;
use crate::core::compiler::compiler_ops::shader_node_island_program::tests::{blur, tint};
use crate::core::compiler::compiler_ops::shader_node_native_evaluator::ShaderNodeNativeEvaluator;
use crate::core::compiler::compiler_ops::shader_node_program::{
    ShaderNodeInputValueType, ShaderNodeProgram,
};
use crate::core::context::{
    NodeOutputPixelBufferPoolOfOneNativeNode, RuntimeContextFullAccess, RuntimeContextLimitedAccess,
};
use crate::core::descriptors::{
    NodeClassImportPath, NodeClassShortName, NodeDescriptor, NodeKind, PinDeclaration, PinType,
    PortDescriptor,
};
use crate::core::execution::{ExecutionConfig, ProcessExecution};
use crate::core::nodes::{DynGeneratedNode, HowANodeOfADescribedTypeRuns, NODE_REGISTRY, NodeSpec};
use crate::core::rhi::TextureFormat;
use crate::core::runtime::RuntimeOperations;
use crate::core::test_support::skipped_for_want_of_memory_export;
use crate::core::{InputLinkPortRef, NodeRunId, OutputLinkPortRef};
use crate::iceoryx2::{
    InputMailboxes, InputMailboxesInner, MessageGroupBoundary, OutputWriter, OutputWriterInner,
};
use streamlib_ipc_types::{
    DataChannelPayloadDescriptor, ImageFrameDescriptorBody, ImageFrameH273Color,
};

/// The side of each picture, small enough that a software GPU draws it well within a frame.
const SIDE: u32 = 32;

/// How often the source writes a picture.
const A_PICTURE_EVERY_MS: u32 = 33;

/// How many pictures reached the end of the chain.
static PICTURES_AT_THE_END: AtomicUsize = AtomicUsize::new(0);

/// A node writing a numbered picture at each run.
struct PictureSourceOfATest {
    descriptor: NodeDescriptor,
    output: Option<OutputWriter>,
    pictures: Option<NodeOutputPixelBufferPoolOfOneNativeNode>,
    next_number: i64,
}

impl DynGeneratedNode for PictureSourceOfATest {
    fn __generated_setup(&mut self, ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        self.pictures = Some(
            ctx.gpu_limited_access()
                .host_inner()
                .create_node_output_pixel_buffer_pool_for_a_native_node("a-picture-source"),
        );
        Ok(())
    }

    fn __generated_teardown(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        self.pictures = None;
        Ok(())
    }

    fn process(&mut self, _ctx: &RuntimeContextLimitedAccess<'_>) -> Result<()> {
        let (Some(pictures), Some(output)) = (&mut self.pictures, &self.output) else {
            return Ok(());
        };
        let format = TextureFormat::Rgba8Unorm;
        let picture = pictures.acquire_the_next_output_pixel_buffer(
            SIDE,
            SIDE,
            format.host_view_pixel_format().expect("a pixel format"),
        )?;
        picture
            .pixel_buffer
            .write_this_plane_from(0, &[200, 100, 0, 255].repeat((SIDE * SIDE) as usize))?;
        self.next_number += 1;
        output.write_bytes_described_by(
            "video",
            &[],
            self.next_number,
            MessageGroupBoundary::StartsGroup,
            DataChannelPayloadDescriptor::image_frame(ImageFrameDescriptorBody {
                slot: picture.gpu_pool_slot_frame.expect("a leased slot"),
                width: SIDE,
                height: SIDE,
                format: format as u32,
                color: ImageFrameH273Color::UNSPECIFIED,
                color_space: 0,
            }),
        )
    }

    fn start(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        Ok(())
    }

    fn stop(&mut self, _ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
        Ok(())
    }

    fn name(&self) -> &str {
        "PictureSourceOfATest"
    }

    fn descriptor(&self) -> Option<NodeDescriptor> {
        Some(self.descriptor.clone())
    }

    fn execution_config(&self) -> ExecutionConfig {
        ExecutionConfig::new(ProcessExecution::Continuous {
            interval_ms: A_PICTURE_EVERY_MS,
        })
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

/// The end of the chain, counting each picture that reaches it.
#[crate::node(
    execution = reactive,
    input("video", delivery_profile = "ordered", pin_type = Texture),
)]
pub(crate) fn the_end_of_a_chain_counting_each_picture(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| {
        while inputs.read_raw("video")?.is_some() {
            PICTURES_AT_THE_END.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

fn an_image_port(name: &str) -> PortDescriptor {
    PortDescriptor::new(
        name,
        "",
        true,
        PinDeclaration::exactly(PinType::Texture {
            pixel_formats: Vec::new(),
        }),
    )
}

fn a_node_type(name: &str, node_kind: NodeKind) -> NodeDescriptor {
    let mut descriptor = NodeDescriptor::new(
        NodeClassShortName::new(name).expect("a short name"),
        NodeClassImportPath::new(format!("a_chain_for_a_test:{name}")).expect("an import path"),
        "a node type for a test",
    );
    descriptor.node_kind = node_kind;
    descriptor
}

fn the_picture_source_type() -> NodeClassImportPath {
    let descriptor =
        a_node_type("PictureSourceOfATest", NodeKind::Process).with_output(an_image_port("video"));
    let node_type = descriptor.node_class_import_path.clone();
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<TheEndOfAChainCountingEachPicture::Node>();
        let described = descriptor.clone();
        NODE_REGISTRY
            .register_with_a_constructor_for_a_test(
                descriptor,
                Box::new(move |_node| {
                    Ok(Box::new(PictureSourceOfATest {
                        descriptor: described.clone(),
                        output: None,
                        pictures: None,
                        next_number: 0,
                    }))
                }),
            )
            .expect("register the picture source");
    });
    node_type
}

/// Have `project` resolve a shader node type running `program`, as describing a shader function
/// of its own would.
fn a_shader_type_of(
    project: &LoadedProjectInThisRuntime,
    name: &str,
    program: ShaderNodeProgram,
) -> NodeClassImportPath {
    let mut descriptor = a_node_type(name, NodeKind::Shader).with_output(an_image_port("result"));
    for input in &program.inputs {
        let port = match &input.value_type {
            ShaderNodeInputValueType::ImageFrame => an_image_port(&input.port),
            ShaderNodeInputValueType::Numbers(pin_type) => PortDescriptor::new(
                input.port.as_str(),
                "",
                false,
                PinDeclaration::exactly(pin_type.clone()),
            ),
        };
        descriptor = descriptor.with_input(port.with_delivery_profile("newest"));
    }
    let node_type = descriptor.node_class_import_path.clone();
    let described = descriptor.clone();
    project
        .node_types_this_project_resolves()
        .register_a_type_described_in_this_projects_node_interpreter(
            descriptor,
            HowANodeOfADescribedTypeRuns::OnTheNativeShaderEvaluatorOfItsIsland {
                shader_node_program: program.clone(),
                evaluator_of_the_island_it_hosts: Box::new(move |node| {
                    Ok(Box::new(ShaderNodeNativeEvaluator::for_the_node(
                        node,
                        described.clone(),
                        program.clone(),
                    )))
                }),
            },
        )
        .expect("the project resolves the shader type");
    node_type
}

/// Wait until `count` more pictures reach the end of the chain.
fn wait_for_more_pictures_at_the_end(count: usize) {
    let enough = PICTURES_AT_THE_END.load(Ordering::SeqCst) + count;
    let deadline = Instant::now() + Duration::from_secs(30);
    while PICTURES_AT_THE_END.load(Ordering::SeqCst) < enough {
        assert!(Instant::now() < deadline, "the chain's output stopped");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A viewer opened on a shader node fused into the last of its chain compiles the shaders of both
/// before it takes the fused one's place, and the frames drawn from then on compile none.
///
/// Mental-revert: placing the islands anew at once prepares no kernel, and both nodes compile at
/// their next picture, holding the output up; preparing a kernel for an Image other than the one
/// its node reads compiles it again at that picture.
#[test]
#[serial]
fn a_viewer_opened_on_a_fused_shader_node_has_its_shaders_compiled_first() {
    let async_runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a tokio runtime builds");
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "fused-viewed");
    let add = |node_type: NodeClassImportPath| -> NodeRunId {
        project
            .add_node(NodeSpec::new(node_type, serde_json::Value::Null))
            .expect("the node is added")
    };
    let source = add(the_picture_source_type());
    let fused = add(a_shader_type_of(&project, "tint", tint()));
    let last = add(a_shader_type_of(&project, "blur", blur()));
    let end = add(TheEndOfAChainCountingEachPicture::node_class_import_path());
    for ((from, output), (to, input)) in [
        ((&source, "video"), (&fused, "image")),
        ((&fused, "result"), (&last, "image")),
        ((&last, "result"), (&end, "video")),
    ] {
        project
            .connect(
                OutputLinkPortRef::new(from.clone(), output),
                InputLinkPortRef::new(to.clone(), input),
            )
            .expect("the chain links");
    }
    project.start().expect("the project starts");
    let gpu = project
        .runtime_context
        .lock()
        .as_ref()
        .expect("the project runs")
        .gpu
        .clone();
    // A shader node writes a picture a node interpreter can open, so a device handing no memory to
    // another process draws none.
    if skipped_for_want_of_memory_export(&gpu) {
        drop(gpu);
        runner.shut_down().expect("the engine shuts down");
        return;
    }
    wait_for_more_pictures_at_the_end(10);
    let node_uuid = project.compiler.scope_reading(|graph| {
        let fused = graph.traversal().v(&fused).first().expect("the fused node");
        fused.node_uuid.to_string()
    });
    let compiled_before = gpu.slang_shader_compiler_invocation_count();

    let viewer = async_runtime
        .block_on(project.open_a_viewer_of_an_output_port(node_uuid, "result".into(), None))
        .expect("the viewer opens");
    wait_for_more_pictures_at_the_end(10);
    let prepared = project
        .compiler
        .scope_reading(|graph| how_many_kernels_were_prepared_for_the_viewers_of(graph, &fused));
    let compiled = gpu.slang_shader_compiler_invocation_count() - compiled_before;
    drop(viewer);
    drop(gpu);
    runner.shut_down().expect("the engine shuts down");

    assert_eq!(prepared, 2, "the viewed node's shader and the last one's");
    // The viewed node's was a kernel of its own already, as the last one samples beyond a pixel.
    assert_eq!(compiled, 1, "the frames drawn since compiled more");
}
