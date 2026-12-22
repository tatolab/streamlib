import pathlib,re,json
R=pathlib.Path.home()/"worktrees/tat-1166-gpu-sharing"
def sub(path,old,new,count=1):
    p=R/path; s=p.read_text(); assert s.count(old)>=1,(path,old[:60]); assert count!=1 or s.count(old)==1,(path,"not unique",old[:60],s.count(old))
    p.write_text(s.replace(old,new))
E="runtime/streamlib-engine/src/"
PL=E+"core/compiler/compiler_ops/subprocess_escalate/pass_lists/linux_and_macos.rs"
# 1. completion watcher
sub(PL,"        PassListHandedOff::AtItsSubmit { times, in_flight } => {\n","""        PassListHandedOff::AtItsSubmit { times, in_flight } => {
            if let Some(submission) = in_flight.submission() {
                tat_1166_watch_the_completion(host_gpu_context, submission, numbered.batch_number, passes_run);
            }
""")
p=R/PL; p.write_text(p.read_text()+'''
/// TAT-1166 experiment: writes when each handed-off pass list completed on the GPU, from a thread
/// blocked on its submission's timeline value, to the file `TAT1166_COMPLETIONS_FILE` names.
fn tat_1166_watch_the_completion(
    gpu: &crate::core::context::GpuContext,
    submission: crate::core::rhi::GpuQueueSubmissionsSnapshot,
    batch_number: u64,
    passes_run: impl std::fmt::Debug,
) {
    use std::io::Write as _;
    type Watched = (
        std::sync::Arc<crate::core::rhi::GpuDevice>,
        crate::core::rhi::GpuQueueSubmissionsSnapshot,
        u64,
        i64,
    );
    static WATCHER: std::sync::OnceLock<Option<std::sync::mpsc::Sender<Watched>>> =
        std::sync::OnceLock::new();
    let _ = &passes_run;
    let watcher = WATCHER.get_or_init(|| {
        let path = std::env::var_os("TAT1166_COMPLETIONS_FILE")?;
        let mut file = std::fs::File::create(path).ok()?;
        let (sender, receiver) = std::sync::mpsc::channel::<Watched>();
        std::thread::Builder::new()
            .name("tat1166-watch".into())
            .spawn(move || {
                for (device, submission, batch_number, submitted_ns) in receiver {
                    let done = device.wait_for_every_queue_submission_in_snapshot(
                        &submission,
                        std::time::Duration::from_secs(5),
                    );
                    let completed_ns = tat_1166_monotonic_ns();
                    let _ = writeln!(
                        file,
                        "{batch_number}\\t{submitted_ns}\\t{completed_ns}\\t{}",
                        matches!(done, Ok(true))
                    );
                }
            })
            .ok()?;
        Some(sender)
    });
    if let Some(watcher) = watcher {
        let _ = watcher.send((
            std::sync::Arc::clone(gpu.device()),
            submission,
            batch_number,
            tat_1166_monotonic_ns(),
        ));
    }
}

fn tat_1166_monotonic_ns() -> i64 {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `now` is a valid timespec for the call to write.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec * 1_000_000_000 + now.tv_nsec
}
''')
# 2. queue priority
DC=E+"vulkan/rhi/device/vulkan_device/device_creation.rs"
sub(DC,"        let queue_create_infos: Vec<vk::DeviceQueueCreateInfo> = HostVulkanQueueFamilySelection {","""        let tat_1166_high = std::env::var_os("TAT1166_QUEUE_PRIORITY").is_some_and(|v| v == "high");
        let mut tat_1166_priority = vk::DeviceQueueGlobalPriorityCreateInfo::builder()
            .global_priority(vk::QueueGlobalPriority::HIGH)
            .build();
        let tat_1166_priority: *mut vk::DeviceQueueGlobalPriorityCreateInfo = &mut tat_1166_priority;
        let queue_create_infos: Vec<vk::DeviceQueueCreateInfo> = HostVulkanQueueFamilySelection {""")
sub(DC,"""            vk::DeviceQueueCreateInfo::builder()
                .queue_family_index(family_index)
                .queue_priorities(&queue_priorities)
                .build()
        })""","""            let mut info = vk::DeviceQueueCreateInfo::builder()
                .queue_family_index(family_index)
                .queue_priorities(&queue_priorities)
                .build();
            if tat_1166_high {
                info.next = tat_1166_priority as *const std::ffi::c_void;
            }
            info
        })""")
sub(DC,"        let has_memory_budget = {\n            let memory_budget_ext","""        if tat_1166_high {
            device_extensions.push(c"VK_KHR_global_priority".as_ptr());
        }
        let has_memory_budget = {
            let memory_budget_ext""")
sub(DC,"""                .map_err(|vulkan_error| {
                VulkanDevicePassOverReason::LogicalDeviceCreationRefused { vulkan_error }
            })?,
        };""","""                .map_err(|vulkan_error| {
                if tat_1166_high {
                    tracing::error!("TAT-1166 vkCreateDevice at global priority HIGH refused: {vulkan_error:?}");
                }
                VulkanDevicePassOverReason::LogicalDeviceCreationRefused { vulkan_error }
            })?,
        };
        if tat_1166_high {
            tracing::info!("TAT-1166 every engine queue created at VK_QUEUE_GLOBAL_PRIORITY_HIGH");
        }""")
# 3. Scene Render: when each frame began
sub("packages/tatolab-scene/python/tatolab/scene/scene_render_timings.py",'            "face_point_count": face_point_count,\n        }\n','            "face_point_count": face_point_count,\n            "began_ns": int(began * 1e9),\n        }\n')
# 4. model nodes
AI="packages/tatolab-ai/python/tatolab/ai/"
(R/AI/"tat_1166_gpu_turn.py").write_text('''# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""TAT-1166 experiment: how a model takes its turn at the GPU, and when each part happened."""

from __future__ import annotations

import fcntl
import os

from tatolab.sdk import log, monotonic_now_ns

LOCK_FILE = os.path.expanduser("~/worktrees/tat-1166-gpu-sharing/target/tat-1166-gpu-turn.lock")


class GpuTurn:
    """One node\'s turns: `paced`, `locked` (paced, inside one machine-wide flock) or `unpaced`."""

    def __init__(self, model: str) -> None:
        self.model = model
        self.lock_fd = -1
        self.asked_ns = self.held_ns = self.began_ns = self.synced_ns = 0
        self.locked = False

    def ask(self, how: str) -> None:
        self.asked_ns = monotonic_now_ns()
        if how == "locked":
            if self.lock_fd < 0:
                self.lock_fd = os.open(LOCK_FILE, os.O_RDWR | os.O_CREAT | os.O_CLOEXEC, 0o644)
            fcntl.flock(self.lock_fd, fcntl.LOCK_EX)
            self.locked = True
        self.held_ns = monotonic_now_ns()

    def begin(self) -> None:
        self.began_ns = monotonic_now_ns()

    def gpu_work_done(self) -> None:
        import torch

        torch.cuda.synchronize()
        self.synced_ns = monotonic_now_ns()
        self.release()

    def release(self) -> None:
        if self.locked:
            self.locked = False
            fcntl.flock(self.lock_fd, fcntl.LOCK_UN)

    def record(self, how: str, frame_timestamp_ns: int) -> None:
        log.debug(
            "TAT-1166 inference",
            model=self.model, how=how, pid=os.getpid(), asked_ns=self.asked_ns, held_ns=self.held_ns,
            began_ns=self.began_ns, synced_ns=self.synced_ns, frame_ns=frame_timestamp_ns,
        )


def save_once(path: str, tensor: object) -> None:
    """Keep a model\'s output beside `path`, for the still texture standing in for it."""
    if path and not os.path.exists(path):
        import numpy

        with open(path + ".part", "wb") as file:
            numpy.save(file, tensor.detach().cpu().numpy())  # type: ignore[attr-defined]
        os.replace(path + ".part", path)
''')
INP='''    gpu_turn: Input[Annotated[str, Description("TAT-1166: paced, locked or unpaced"), Label("GPU turn")]] = Input("paced"),
    save_output_to: Input[Annotated[str, Description("TAT-1166: where to keep one output"), Label("Save output to")]] = Input(""),
'''
for f,out,model,fn in ((AI+"segment_body_parts.py","    person: OutputPin[\n","segment body parts","segment_and_hand_on_the_masks"),(AI+"estimate_depth.py","    depth: OutputPin[\n","estimate depth","estimate_and_hand_on_depth")):
    sub(f,out,INP+out)
    sub(f,"from .inference_paced_around_the_render import InferencePacedAroundTheRender\n","from .inference_paced_around_the_render import InferencePacedAroundTheRender\nfrom .tat_1166_gpu_turn import GpuTurn, save_once\n")
    sub(f,f'    inferences = InferencePacedAroundTheRender("{model}")\n',f'    inferences = InferencePacedAroundTheRender("{model}")\n    turn = GpuTurn("{model}")\n    inferences_done = 0\n')
    sub(f,f'''        if not inferences.wait_for_the_turn_of_an_inference(
            frame_ctx, record_each_inference.get()
        ):
            return
        with each_inference_recorded("{model}", record_each_inference.get()):
            {fn}(frame_ctx, frame)
''',f'''        how = gpu_turn.get()
        turn.ask(how)
        try:
            if how != "unpaced" and not inferences.wait_for_the_turn_of_an_inference(
                frame_ctx, record_each_inference.get()
            ):
                return
            turn.begin()
            with each_inference_recorded("{model}", record_each_inference.get()):
                {fn}(frame_ctx, frame)
            turn.record(how, frame.timestamp_ns)
        finally:
            turn.release()
''')
sub(AI+"segment_body_parts.py","                mask_textures.append((mask_output, mask_texture))\n        for mask_output","""                mask_textures.append((mask_output, mask_texture))
        turn.gpu_work_done()
        nonlocal inferences_done
        inferences_done += 1
        if inferences_done == 200:
            save_once(save_output_to.get(), masks.person)
        for mask_output""")
sub(AI+"estimate_depth.py","                depth_view.copy_(nearness.reshape(depth_view.shape))\n","""                depth_view.copy_(nearness.reshape(depth_view.shape))
        turn.gpu_work_done()
        nonlocal inferences_done
        inferences_done += 1
        if inferences_done == 200:
            save_once(save_output_to.get(), nearness)
""")
# 5. still textures and the picture saver
(R/AI/"tat_1166_still_textures.py").write_text('''# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""TAT-1166 experiment: still mask and depth textures standing in for a model, and a saver of one picture."""

from __future__ import annotations

import os
from collections.abc import Callable
from typing import Annotated, Any

import numpy
from tatolab.sdk import (
    ColorInfo, Description, Input, InputPin, Label, NodeOutputTextureRing, OutputPin,
    RuntimeContextFullAccess, RuntimeContextLimitedAccess, StreamDelivery, Texture,
    TexturePixelFormats, TextureToWrite, log, node,
)

USAGE = ["storage_binding", "texture_binding"]


def _still(texture_format: str, image: Any, video: Any, output: Any) -> Callable[[RuntimeContextLimitedAccess], None]:
    ring = NodeOutputTextureRing(texture_format, USAGE)
    filled: "set[str]" = set()

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        frame = video.read()
        if frame is None:
            return
        height, width = image.shape
        texture = ring.next_texture_for_this_frame(ctx.gpu_limited_access, width, height)
        slot = texture.surface_id.split("#")[0]
        if slot not in filled:
            texture.lock(read_only=False)
            try:
                pixels = texture.as_numpy()
                pixels[...] = image.reshape(pixels.shape)
            finally:
                texture.unlock()
            filled.add(slot)
            log.info(f"TAT-1166 still {texture_format}: slot {slot} filled, {len(filled)} in all")
        output.write(TextureToWrite.of_texture(texture, ColorInfo()), timestamp_ns=frame.timestamp_ns)

    return each_frame


Video = InputPin[Annotated[Texture, StreamDelivery("newest"), Description("Frames to keep time with"), Label("Video")]]


@node(execution="reactive")
def StillMask(
    *,
    video: InputPin[Annotated[Texture, StreamDelivery("newest"), Description("Frames to keep time with"), Label("Video")]],
    image_path: Input[Annotated[str, Description("A saved array"), Label("Image")]] = Input(""),
    image: OutputPin[Annotated[Texture, TexturePixelFormats("r8_unorm"), Description("The still mask"), Label("Image")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    mask = numpy.load(image_path.get())
    if mask.dtype != numpy.uint8:
        mask = (mask.clip(0.0, 1.0) * 255.0).round().astype(numpy.uint8)
    return _still("r8_unorm", mask, video, image)


@node(execution="reactive")
def StillDepth(
    *,
    video: InputPin[Annotated[Texture, StreamDelivery("newest"), Description("Frames to keep time with"), Label("Video")]],
    image_path: Input[Annotated[str, Description("A saved array"), Label("Image")]] = Input(""),
    image: OutputPin[Annotated[Texture, TexturePixelFormats("r32_float"), Description("The still depth"), Label("Image")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    return _still("r32_float", numpy.load(image_path.get()).astype(numpy.float32), video, image)


@node(execution="reactive")
def SavesOnePicture(
    *,
    picture: InputPin[Annotated[Texture, StreamDelivery("newest"), Description("Pictures"), Label("Picture")]],
    trigger: Input[Annotated[str, Description("The file whose appearance asks for a picture; it holds where to save it"), Label("Trigger")]] = Input(""),
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    saved = ""

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal saved
        frame = picture.read()
        if frame is None or not os.path.exists(trigger.get()):
            return
        with open(trigger.get()) as file:
            wanted = file.read().strip()
        if not wanted or wanted == saved:
            return
        with frame.cpu() as pixels:
            numpy.save(wanted, numpy.ascontiguousarray(pixels))
        saved = wanted
        log.info(f"TAT-1166 picture saved to {wanted}")

    return each_frame
''')
sub("packages/tatolab-ai/pyproject.toml",'SegmentBodyParts = "tatolab.ai.segment_body_parts:SegmentBodyParts"\n','''SegmentBodyParts = "tatolab.ai.segment_body_parts:SegmentBodyParts"
StillMask = "tatolab.ai.tat_1166_still_textures:StillMask"
StillDepth = "tatolab.ai.tat_1166_still_textures:StillDepth"
SavesOnePicture = "tatolab.ai.tat_1166_still_textures:SavesOnePicture"
''')
# 6. xtask: short roots, the picture trigger, model-only projects
X="xtask/src/stress_benchmark/"
sub(X+"own_runtime/mod.rs",'.prefix("stress-benchmark-root-")','.prefix("r-")')
sub(X+"mod.rs","    std::thread::sleep(warm_up);\n","""    let picture_wait = Duration::from_secs(4).min(warm_up);
    std::thread::sleep(warm_up - picture_wait);
    let trigger = std::env::var_os("TAT1166_PICTURE_TRIGGER").map(PathBuf::from);
    if let Some(trigger) = &trigger {
        std::fs::write(trigger, out.join("picture.npy").display().to_string())?;
    }
    std::thread::sleep(picture_wait);
    if let Some(trigger) = &trigger {
        std::fs::remove_file(trigger)?;
    }
""")
sub(X+"mod.rs","""        .iter()
        .map(|record| record.host_ns)
        .max()
        .context("no frame is recorded")""","""        .iter()
        .map(|record| record.host_ns)
        .chain(records_in::<InferenceRecord>(log)?.iter().map(|record| record.host_ns))
        .max()
        .context("no frame is recorded")""")
sub(X+"mod.rs","    let gpu_sharing = GpuSharingWatch::start(runtime.pid());\n","""    std::fs::write(
        out.join("window.txt"),
        format!("{} {}\\n", window.start_ns(), window.end_ns()),
    )?;
    let gpu_sharing = GpuSharingWatch::start(runtime.pid());
""")
