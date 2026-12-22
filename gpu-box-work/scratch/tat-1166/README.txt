TAT-1166: how AI models and rendering share one RTX 3090 (a throwaway experiment; nothing here is meant to be merged)

BASE
  tat-1166-worktree.patch applies to tatolab/streamlib commit 232c30aae891f7c8e0ab6ccbabaab06e0efb8e2c
  (git worktree add --detach ~/worktrees/tat-1166-gpu-sharing 232c30aae ; git apply tat-1166-worktree.patch).
  It holds the engine's completion watcher, the timing and compiled-form inputs of the two model nodes, the synthetic
  loads, the still textures, the changed stress-benchmark command and the generated comps.
  The home path is written as ~ in every copy here. Python and JSON do not expand ~ by themselves: before running,
  replace "~/worktrees" in the comps (or regenerate them with scripts/comps.py) and in any path a script passes on.
  scripts/ belongs in ~/worktrees/scratch/tat-1166/.

NEEDED BESIDES
  ~/worktrees/t1091-work/bin/ci-gate.sh and gpu.lock (the shared turn at the GPU; not included).
  tensorrt-venv: scripts/install.sh (tensorrt-cu13 11.5.0.63, onnx, onnxscript). Model weights come from their usual
  sources. The Python scripts run in the .venv of a finished stress run (runs/smoke/...), with torch 2.16.0.

WHAT RUNS WHAT, IN ORDER
  1 build.sh                   the release xtask and runtime unit, in the worktree's own target/
  2 comps.py                   writes the comps and still/card-mask.npy (reads compiled.json if pick.py has written it)
  3 run.sh smoke 8 12 tat1166-4-locked      the harness test; also saves the still depth and segmenter mask that the
                               configurations without a model need
  4 run.sh one-r1 / one-r2 60 30 ...        set one, configurations 1 to 4, second round reversed           DONE
  5 calibrate.py (job.sh)      sizes loads A to D, writes loads.json                                        DONE
  6 all.sh runs the rest:
      batch.sh lists/depth, lists/segmentation   download.py, export.py, build_engine.py, forms.py          DONE
      pick.py, comps.py        the fastest compiled form per model at today's precision                     DONE
      run.sh g-r1 / g-r2       the render alone and beside TensorRT builds (build_loop.py)     round 1 of the render alone
                               done; the run beside a build was stopped by a CI job; NOT DONE
      run.sh x-r1 / x-r2       each model beside the render, uncompiled and compiled                        NOT DONE
      set2.sh                  torch.compile of the segmenter with plain constants, solo.py, loads A to D, two C
                               loads without and with a lock, B in steps, configuration 5 (unpaced)         NOT DONE
  run.sh  one stress run at a time under the lock, put aside and run again if a CI job or a compiler overlaps it
  job.sh, batch.sh   the same for one Python script, or a list of them
  models.py  loads the two models, makes their inputs, and measures how far an answer is from today's
  analyse.py, table2.py, formtable.py   turn runs and jobs into rows (definitions of "late" and the beat are in analyse.py)
  kill.py, kill_load.py   the dropped kill runs; never run.  prio.c   the queue priority probe; its output is prio.txt
  earlier-scripts/   versions that forms.py and export.py replaced; not used for any result

RESULTS
  table-render-runs.txt, table-model-forms.txt   every finished row
  jobs/<name>/   form.json or out.txt of each script      runs/<tag>/<configuration>/   analysis.json, the raw frame and
  inference times (frames-and-inferences.tsv.gz), GPU completion times (completions.tsv.gz) and what else was running
  Not included: engines, ONNX files, weights, environments, saved pictures and arrays, full project logs.

KNOWN DOUBTS
  The GPU clock is lower with no AI (about 1710 to 1830 MHz) than with a model (about 1900).
  A saved picture is an input of models.py (runs/one-r1/tat1166-1-no-ai); it is not included, so a rerun makes its own.
  jobs/segmentation-*-default-* and -reduce-overhead-* failed (torch.compile and the TFLite runner's numpy constants).
  Seconds since the desktop was last touched were recorded in watch.txt on the machine and are left out here.
