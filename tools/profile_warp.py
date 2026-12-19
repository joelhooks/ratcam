"""Time pieces of the warp network in Core ML (GPU) to find the bottleneck."""
import sys, time
from pathlib import Path
import numpy as np, torch, torch.nn.functional as F, coremltools as ct
import lp_common as C
sys.argv += [] ; lp = C.lp_dir(None); torch.set_grad_enabled(False)
exec(open(Path(__file__).with_name("convert_coreml.py")).read().split("ap = argparse")[0])  # pull in cast fix
m = C.load_models(lp, "cpu")
for mod in m.values():
    for p in mod.parameters(): p.requires_grad_(False)
C.patch_grid_sample_3d(True); C.upsample_patch(); C.patch_dense_motion()
W = m["W"]; dm = W.dense_motion_network
feat = torch.rand(1, 32, 16, 64, 64); f4 = torch.rand(1, 4, 16, 64, 64)
grid1 = torch.rand(1, 16, 64, 64, 3) * 2 - 1; grid22 = torch.rand(22, 16, 64, 64, 3) * 2 - 1
inp105 = torch.rand(1, 110, 16, 64, 64)
class Wr(torch.nn.Module):
    def __init__(s, fn): super().__init__(); s.fn = fn
    def forward(s, *x): return s.fn(*x)
cases = {
  "gs_warp_32ch_1grid": (lambda f, g: C.grid_sample_3d(f, g), (feat, grid1)),
  "gs_dense_4ch_22grids": (lambda f, g: C.grid_sample_3d_shared(f, g), (f4, grid22)),
  "hourglass": (lambda x: dm.hourglass(x), (inp105,)),
  "hourglass+mask7x7x7": (lambda x: dm.mask(dm.hourglass(x)), (inp105,)),
  "third+fourth": (lambda x: W.fourth(W.third(x)), (torch.rand(1, 512, 64, 64),)),
}
only = sys.argv[1].split(",") if len(sys.argv) > 1 else list(cases)
for name, (fn, ex) in cases.items():
    if name not in only: continue
    tr = torch.jit.trace(Wr(fn).eval(), ex, check_trace=False)
    mlm = ct.convert(tr, inputs=[ct.TensorType(f"x{i}", shape=e.shape) for i, e in enumerate(ex)], convert_to="mlprogram",
                     minimum_deployment_target=ct.target.macOS15, compute_units=ct.ComputeUnit.CPU_AND_GPU)
    d = {f"x{i}": e.numpy() for i, e in enumerate(ex)}
    for _ in range(3): mlm.predict(d)
    ts = []
    for _ in range(15):
        t0 = time.perf_counter(); mlm.predict(d); ts.append((time.perf_counter() - t0) * 1000)
    print(f"{name:24s} {np.median(ts):7.2f} ms", flush=True)
