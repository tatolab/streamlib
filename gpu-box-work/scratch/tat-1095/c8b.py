import re,os
T=os.path.expanduser('~/worktrees/tat-1095-draft/runtime/streamlib-engine/src/vulkan/rhi/kernels/vulkan_graphics_kernel/tests/')
rd=lambda p:open(T+p).read()
def wr(p,s): open(T+p,'w').write(s)
p='kernel_construction_and_draws.rs'; s=rd(p)
i=s.index('    // Allocate a dummy texture for the call.'); j=s.index('    let msg = format!("{err}");',i)
s=s[:i]+'''    // Ring depth is 2; slot 2 must fail.
    let err = kernel
        .begin_draw()
        .staged_through_slot(2)
        .err()
        .expect("expected out-of-range error");
'''+s[j:]
s=re.sub(r'@kernel@draw\s*',r'kernel.begin_draw()',s)
s=s.replace('draw_and_wait(&device, &draw, OffscreenColorTarget {\n                texture: &color_target','draw_and_wait(&device, &kernel.begin_draw(), OffscreenColorTarget {\n                texture: &color_target')
s=s.replace('''    // A pass refused while it was recorded leaves the kernel's fence
    // signaled, so the next pass is answered rather than waiting forever.
''','''    // A refused draw leaves the kernel free for the next one, refused alike.
''')
s=s.replace('@fill@draw','let mut draw = fill.begin_draw();\n    draw')
wr(p,s)
for p in ('a_kernel_released_while_another_streams_work_runs.rs','cube_faces_rendered_and_sampled_by_direction.rs','mip_chains_and_level_targets.rs'):
    s=rd(p); out=''; i=0; last=-999
    for m in re.finditer(r'@(kernel|fill)@draw',s):
        out+=s[i:m.start()]+('draw' if m.start()-last<220 else f'let mut draw = {m[1]}.begin_draw();\n    draw'); last=m.start(); i=m.end()
    s=out+s[i:]
    if p.startswith('cube'):
        a=s.index('fn sampled_by_direction'); k=s.index('"fill-refused"'); s=s[:k]+s[k:].replace('&draw,','&fill.begin_draw(),')
    if p.startswith('mip'):
        k=s.index('// A level the chain does not have is refused too.'); s=s[:k]+s[k:].replace('&draw,','&fill.begin_draw(),',1)
    wr(p,s)
# the depth-tested draw
p='../../../../../core/compiler/compiler_ops/subprocess_escalate/graphics/tests/depth_tested_draw_tests.rs'; s=rd(p)
assert s.count('kernel.offscreen_render(\n                    ')==3
s=re.sub(r'kernel\.offscreen_render\(\s*0,\s*&\[(OffscreenColorTarget \{.*?\n\s*\})\],\s*Some\((OffscreenDepthTarget \{.*?\n\s*\})\),',r'draw_and_wait(\1, \2,',s,flags=re.S)
s=s.replace('''            for side in [64u32, 96] {
                let color = full''','''            let mut recorder = full.create_command_recorder("rust-node-depth-tested")?;
            let mut draw_and_wait = |color: OffscreenColorTarget<'_>,
                                     depth: OffscreenDepthTarget<'_>,
                                     extent: (u32, u32),
                                     draw: OffscreenDraw| {
                recorder.begin()?;
                recorder.record_an_offscreen_draw(
                    &kernel.begin_draw(),
                    &[color],
                    Some(depth),
                    extent,
                    draw,
                )?;
                recorder.submit_and_wait()
            };

            for side in [64u32, 96] {
                let color = full''',1)
wr(p,s)
# the fixture node
p='../../../../../../../../packages/test-fixtures/nodes/graphics_kernel_smoke_test_node.rs'; s=rd(p)
def r(a,b):
    global s
    assert s.count(a)==1,a; s=s.replace(a,b)
r('runs a single offscreen_render() to assert','records and submits a single offscreen draw to assert')
r('''    kernel
        .set_push_constants_value(0, &variant)
''','''    let mut staged = kernel.begin_draw();
    staged
        .set_push_constants_value(&variant)
''')
i=s.index('    kernel\n        .offscreen_render('); j=s.index('    Ok(())\n}',i)
s=s[:i]+'''    let target = OffscreenColorTarget {
        texture: texture_handle.texture(),
        mip_level: 0,
        array_layer: 0,
        start: OffscreenAttachmentStart::ClearTo([0.0, 0.0, 0.0, 1.0]),
    };
    let mut recorder = full
        .create_command_recorder("graphics_kernel_smoke")
        .map_err(|e| Error::Runtime(format!("create_command_recorder: {e}")))?;
    recorder
        .begin()
        .and_then(|()| {
            recorder.record_an_offscreen_draw(
                &staged,
                &[target],
                None,
                (SMOKE_SURFACE_SIZE, SMOKE_SURFACE_SIZE),
                draw,
            )
        })
        .and_then(|()| recorder.submit_and_wait())
        .map_err(|e| Error::Runtime(format!("the offscreen draw: {e}")))?;

'''+s[j:]
wr(p,s)
