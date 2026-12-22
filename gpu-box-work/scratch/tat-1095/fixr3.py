import os
exec(open(os.path.expanduser('~/worktrees/scratch/tat-1095/fixr1.py')).read().split('# --- compiles_as')[0])
T='core/compiler/compiler_ops/subprocess_escalate/graphics/tests/'
s=open(R+T+'a_retained_program_s_render_graph_tests.rs').read()
s=s.replace("    not_shown.pass_enabled.set(SHOW_THE_COPY, false);\n","    not_shown.pass_enabled = FrameProgramPassEnableBits::NONE;\n",1)
s=s.replace("""    const SHOW_THE_COPY: u32 = 0;
""","",1).replace("enabled_by(show_the_copy, SHOW_THE_COPY)","enabled_by(show_the_copy, 0)",1)
s=s.replace("use crate::iceoryx2::{FrameProgramTickAnswered, FrameProgramTickOutcome, FrameProgramTickRefusal};","use crate::iceoryx2::{FrameProgramPassEnableBits, FrameProgramTickAnswered, FrameProgramTickOutcome, FrameProgramTickRefusal};",1)
open(R+T+'a_retained_program_s_render_graph_tests.rs','w').write(s)
f=RG+'tests/culled_pass_tests.rs'; s=open(R+f).read()
i=s.index('            passes: vec![pass(\n                "copy it"'); j=s.index('            )],\n',i)+len('            )],\n')
s=s[:i]+'            passes: vec![copy("copy it", 0, 1)],\n'+s[j:]
s=s.replace("use super::{access, buffer, color_image, dispatch, draw, pass};","use super::{access, buffer, color_image, copy, dispatch, draw, pass};",1)
open(R+f,'w').write(s)
f=G+'pass_lowering/tests/what_a_copy_or_a_clear_reaches_tests.rs'
sub(f,("use crate::core::rhi::{PixelFormat, TextureDescriptor};","use crate::core::rhi::{PixelFormat, TextureDescriptor, VulkanLayout};"))
