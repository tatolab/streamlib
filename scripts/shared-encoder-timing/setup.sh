#!/usr/bin/env bash
# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
# Fetches everything and exports the five models. Uses no GPU. Run from this folder, STREAMLIB=<checkout>.
set -euo pipefail; cd "$(dirname "$0")"; export STREAMLIB HF_HOME=$PWD/hf TORCH_HOME=$PWD/torchhome CUDA_VISIBLE_DEVICES=
[ -d radio_repo ] || { git clone -q https://github.com/NVlabs/RADIO radio_repo; git -C radio_repo checkout -q 22e6bdf89b6e62400d048cefe9f738b9174b6f79; }
mkdir -p da3/depth_anything_3/model/utils; touch da3/depth_anything_3/{__init__,model/__init__,model/utils/__init__}.py
for f in model/dpt.py model/utils/head_utils.py; do [ -s da3/depth_anything_3/$f ] || curl -fsSL -o da3/depth_anything_3/$f https://raw.githubusercontent.com/ByteDance-Seed/Depth-Anything-3/main/src/depth_anything_3/$f; done
[ -d v ] || uv venv -q --python 3.12 v; . v/bin/activate
uv pip install -q "torch>=2.10" "torchvision>=0.25" "transformers>=4.56" timm einops safetensors pillow addict numpy sentencepiece protobuf "onnx>=1.18" "onnxscript>=0.5" tflite "tensorrt>=11.5"
for n in today_parts today_depth encoder encoder_depth encoder_depth_cutout; do nice -n 19 python timing.py build-onnx $n 2>&1 | grep -E "^ONNX|Error" ; done
nice -n 19 python timing.py reference 2>&1 | grep -E "^REFERENCE|Error"; ls -la onnx/*/model.onnx box.json reference.pt
