"""One-time export of DataSign/gliner-ja-pii-v1 to ONNX for `redact`.

    uv run --with gliner --with onnx --with onnxruntime scripts/export_model.py ~/.local/share/redact/model

Only the embedding Gather is quantized (fp32 1.2 GB -> ~580 MB, same predictions).
Quantizing MatMul layers (default int8 dynamic) destroys this model's accuracy.
"""
import os, shutil, sys, tempfile
from gliner import GLiNER
from huggingface_hub import hf_hub_download
from onnxruntime.quantization import QuantType, quantize_dynamic

REPO = "DataSign/gliner-ja-pii-v1"
out = os.path.expanduser(sys.argv[1] if len(sys.argv) > 1 else "~/.local/share/redact/model")
os.makedirs(out, exist_ok=True)
with tempfile.TemporaryDirectory() as tmp:
    GLiNER.from_pretrained(REPO, max_width=25).export_to_onnx(tmp)
    quantize_dynamic(f"{tmp}/model.onnx", f"{out}/model.onnx",
                     op_types_to_quantize=["Gather"], weight_type=QuantType.QUInt8)
for f in ("tokenizer.json", "gliner_config.json"):
    shutil.copy(hf_hub_download(REPO, f), f"{out}/{f}")
print("model written to", out)
