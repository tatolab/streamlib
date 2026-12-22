"""Writes one comp per configuration from the stress comp: the same graph, models wired into the card."""
import json, uuid, pathlib, copy
H=pathlib.Path.home(); S=H/"worktrees/scratch/tat-1166"
D=H/"worktrees/tat-1166-gpu-sharing/tests/project-on-runtime/stress-projects"
base=json.loads((D/"virtual-set-with-segmentation-and-depth.comp.json").read_text())
ID={n["name"]:n["id"] for n in base["nodes"]}
NS=uuid.UUID("0b0a1166-0000-4000-8000-000000001166")
def make(name, seg, depth, how="paced", render=True):
    g=copy.deepcopy(base); g["display_name"]=name; g["asset"]=str(uuid.uuid5(NS,name))
    nodes={n["name"]:n for n in g["nodes"]}; links=list(g["links"])
    def add(n,type_,iv,pos): 
        nodes[n]={"id":str(uuid.uuid5(NS,n)),"input_values":iv,"name":n,"studio":{"contract":1,"position":pos},"type":type_}
    def link(a,ap,b,bp): links.append({"source":{"node":nodes[a]["id"],"port":ap},"target":{"node":nodes[b]["id"],"port":bp}})
    def drop(n):
        i=nodes.pop(n)["id"]; links[:]=[l for l in links if i not in (l["source"]["node"],l["target"]["node"])]
    T="tatolab.ai.tat_1166_still_textures:"
    nodes["segment_body_parts"]["input_values"].update(gpu_turn=how,save_output_to=str(S/"still/segmenter-mask.npy"))
    nodes["estimate_depth"]["input_values"].update(gpu_turn=how,save_output_to=str(S/"still/depth.npy"))
    if render:
        nodes["scene_render"]["input_values"].update({"cards.0.prim":"/Set/Presenter","cards.1.prim":"/Set/Presenter"})
        link("pattern","video","scene_render","cards.0.video")
        add("still_card_mask",T+"StillMask",{"image_path":str(S/"still/card-mask.npy")},[250,150]); link("pattern","video","still_card_mask","video"); link("still_card_mask","image","scene_render","cards.0.mask")
        add("saves_a_picture",T+"SavesOnePicture",{"trigger":str(S/"picture-wanted")},[750,0]); link("scene_render","render","saves_a_picture","picture")
        if seg: link("segment_body_parts","person","scene_render","cards.1.mask")
        else: add("still_segmenter_mask",T+"StillMask",{"image_path":str(S/"still/segmenter-mask.npy")},[250,300]); link("pattern","video","still_segmenter_mask","video"); link("still_segmenter_mask","image","scene_render","cards.1.mask")
        if depth: link("estimate_depth","depth","scene_render","cards.0.depth")
        else: add("still_depth",T+"StillDepth",{"image_path":str(S/"still/depth.npy")},[250,450]); link("pattern","video","still_depth","video"); link("still_depth","image","scene_render","cards.0.depth")
    else: drop("scene"); drop("scene_render")
    if not seg: drop("segment_body_parts")
    if not depth: drop("estimate_depth")
    g["nodes"]=list(nodes.values()); g["links"]=links
    (D/f"{name}.comp.json").write_text(json.dumps(g,indent=2)+"\n")
make("tat1166-1-no-ai",False,False); make("tat1166-2-segmentation",True,False)
make("tat1166-3-paced",True,True); make("tat1166-4-locked",True,True,"locked"); make("tat1166-5-unpaced",True,True,"unpaced")
make("tat1166-6-unpaced-high",True,True,"unpaced")
make("tat1166-solo-segmentation",True,False,"unpaced",False); make("tat1166-solo-depth",False,True,"unpaced",False)
import numpy as np
(S/"still").mkdir(exist_ok=True); y,x=np.mgrid[0:720,0:1280].astype(float)
head=((x-640)/95)**2+((y-230)/125)**2; body=((x-640)/270)**4+((y-640)/300)**4
m=np.clip(np.maximum(1-(head-1)*4,1-(body-1)*4),0,1); np.save(S/"still/card-mask.npy",(m*255).round().astype(np.uint8)); print("mask covers",m.mean())
# Set two: configuration 1 with one synthetic load beside it, woken by the pattern's frames.
one=json.loads((D/"tat1166-1-no-ai.comp.json").read_text())
for kind in "ABCD":
    for tag,how in (("i-unpaced","unpaced"),("ii-paced","paced"),("iv-chunked","chunked"),("iv-chunked-anyway","chunked-anyway")):
        if tag=="iv-chunked-anyway" and kind!="B": continue
        name=f"tat1166-{kind.lower()}-{tag}"; g=copy.deepcopy(one); g["display_name"]=name; g["asset"]=str(uuid.uuid5(NS,name)); i=str(uuid.uuid5(NS,"load"))
        g["nodes"].append({"id":i,"input_values":{"kind":kind,"how":how},"name":"synthetic_load","studio":{"contract":1,"position":[250,600]},"type":"tatolab.ai.tat_1166_load_node:SyntheticLoad"})
        g["links"].append({"source":{"node":ID["pattern"],"port":"video"},"target":{"node":i,"port":"video"}})
        (D/f"{name}.comp.json").write_text(json.dumps(g,indent=2)+"\n")

def beside(name,loads):
    g=copy.deepcopy(one); g["display_name"]=name; g["asset"]=str(uuid.uuid5(NS,name))
    for n,iv in enumerate(loads):
        i=str(uuid.uuid5(NS,f"load{n}")); g["nodes"].append({"id":i,"input_values":iv,"name":f"synthetic_load_{n}","studio":{"contract":1,"position":[250,600+150*n]},"type":"tatolab.ai.tat_1166_load_node:SyntheticLoad"})
        g["links"].append({"source":{"node":ID["pattern"],"port":"video"},"target":{"node":i,"port":"video"}})
    (D/f"{name}.comp.json").write_text(json.dumps(g,indent=2)+"\n")
beside("tat1166-e1-kill-mid-inference",[]); beside("tat1166-e2-kill-stuck",[])
beside("tat1166-f-two-c-unlocked",[{"kind":"C","how":"unpaced","label":" first"},{"kind":"C","how":"unpaced","label":" second"}])
beside("tat1166-f-two-c-locked",[{"kind":"C","how":"locked","label":" first"},{"kind":"C","how":"locked","label":" second"}])
# One model beside the render, as it is and in the form `compiled.json` names; and configuration 1 with an engine build beside it.
forms=json.loads((S/"compiled.json").read_text()) if (S/"compiled.json").exists() else {}
for model,node_name,args in (("segmentation","segment_body_parts",(True,False)),("depth","estimate_depth",(False,True))):
    for tag,form in (("eager",""),("compiled",forms.get(model))):
        if form is None: continue
        name=f"tat1166-x-{model}-{tag}"; make(name,*args); q=D/f"{name}.comp.json"; g=json.loads(q.read_text())
        next(n for n in g["nodes"] if n["name"]==node_name)["input_values"]["compiled_form"]=form; q.write_text(json.dumps(g,indent=2)+"\n")
beside("tat1166-g-engine-build-beside",[])
