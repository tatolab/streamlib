# hits.py <tree>: temporary; log each compile (a miss) and, about once a second, both totals of the compile cache
import sys,os
G=sys.argv[1].rstrip('/')+'/runtime/streamlib-engine/src/core/context/gpu_context/'
p=G+'pass_list_planned.rs'; s=open(p).read()
a='        counter.fetch_add(1, Ordering::Relaxed);\n'; assert s.count(a)==1
D=os.path.expanduser('~/worktrees/scratch/tat-1095/hits'); os.makedirs(D,exist_ok=True)
s=s.replace(a,a+'''        {
            use std::io::Write as _;
            static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
            let was_kept = found.as_ref().is_ok_and(|found| found.was_kept);
            let mut last = LAST.lock();
            let is_due = last.is_none_or(|last| last.elapsed().as_millis() > 1000);
            if !was_kept || is_due {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64());
                if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(format!("@D@/{}.tsv", std::process::id())) {
                    let _ = writeln!(file, "{now:.3}\\t{}\\t{}\\t{}\\t{}\\t{}", if was_kept { "total" } else { "miss" }, compiles_kept.is_some(), graph.graph.passes.len(), counted.compiled.load(Ordering::Relaxed), counted.reused.load(Ordering::Relaxed));
                }
                if is_due { *last = Some(std::time::Instant::now()); }
            }
        }
'''.replace('@D@',D))
open(p,'w').write(s)
