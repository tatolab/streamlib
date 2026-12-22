#!/usr/bin/env bash
B(){ echo "$1-$2-export export.py $1 $2"; echo "$1-$2-build build_engine.py engines/$1-$2.onnx"; }
{ echo "depth-download download.py"; B depth float16; echo "depth-float16-build0 build_engine.py engines/depth-float16.onnx 0"
for r in r1 r2; do F="eager default reduce-overhead tensorrt tensorrt-level0"; [ $r = r2 ] && F="tensorrt-level0 tensorrt reduce-overhead default eager"; for f in $F; do echo "depth-float16-$f-$r forms.py depth float16 $f"; done; done; } > lists/depth
{ B segmentation float32; echo "segmentation-float32-build0 build_engine.py engines/segmentation-float32.onnx 0"; B segmentation float16
for r in r1 r2; do F="float32:eager float32:default float32:reduce-overhead float32:tensorrt float32:tensorrt-level0 float16:eager float16:reduce-overhead float16:tensorrt"; [ $r = r2 ] && F=$(echo $F | tr ' ' '\n' | tac); for f in $F; do echo "segmentation-${f/:/-}-$r forms.py segmentation ${f%:*} ${f#*:}"; done; done; } > lists/segmentation
