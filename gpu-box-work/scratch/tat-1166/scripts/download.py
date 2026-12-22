"""download.py <out dir>: the depth model's files into an empty cache, timed."""
import time,sys,os,json,quiet; out=sys.argv[1]; os.environ["HF_HUB_OFFLINE"]="0"
from tatolab.ai import estimate_depth as d; c=d.DEPTH_MODEL_BY_SIZE["small"]
from huggingface_hub import hf_hub_download
import huggingface_hub.constants as k; k.HF_HUB_OFFLINE=False
a=time.perf_counter(); f=[hf_hub_download(c.repository,n,revision=c.revision,cache_dir=out+"/hub",local_files_only=False) for n in ("config.json","model.safetensors")]
print(json.dumps({"download_s":round(time.perf_counter()-a,2),"mib":round(sum(os.path.getsize(x) for x in f)/2**20,1)}))
