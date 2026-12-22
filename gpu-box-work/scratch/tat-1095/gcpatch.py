# gcpatch.py <tree>: TEMPORARY: each frame record says how long Python's collector ran since the last one, and at which generation
import sys
p=sys.argv[1]+'/packages/tatolab-scene/python/tatolab/scene/scene_render_timings.py'
s=open(p).read()
a='class EachFrameRecorded:\n'; assert s.count(a)==1
s=s.replace(a,'''import gc as _gc
_COLLECTED = [0.0, 0.0, -1, 0]


def _collected(phase, info):
    now = time.perf_counter()
    if phase == "start":
        _COLLECTED[0] = now
    else:
        _COLLECTED[1] += (now - _COLLECTED[0]) * 1000.0
        _COLLECTED[2] = max(_COLLECTED[2], info["generation"])
        _COLLECTED[3] += 1


_gc.callbacks.append(_collected)


'''+a)
b='            "face_point_count": face_point_count,\n'; assert s.count(b)==1
s=s.replace(b,b+'            "gc_ms": _COLLECTED[1],\n            "gc_generation": _COLLECTED[2],\n            "gc_times": _COLLECTED[3],\n')
c='        if began_before is not None:\n            attributes["frame_period_ms"]'; assert s.count(c)==1
s=s.replace(c,'        _COLLECTED[1:] = [0.0, -1, 0]\n'+c)
open(p,'w').write(s)
