"""One-time export of a GLiNER PII model to ONNX for `noexfil`.

    uv run --with gliner --with onnx --with onnxruntime scripts/export_model.py [--lang ja|en] [OUT_DIR]

Only the embedding Gather is quantized (fp32 -> int8 weights, same predictions
for the ja model; not independently verified for en). Quantizing MatMul
layers (default int8 dynamic) destroys the ja model's accuracy.
"""
import argparse
import os
import shutil
import tempfile

from gliner import GLiNER
from huggingface_hub import hf_hub_download
from onnxruntime.quantization import QuantType, quantize_dynamic

# repo id, default output dir name (relative to ~/.local/share/noexfil/)
MODELS = {
    "ja": ("DataSign/gliner-ja-pii-v1", "model"),
    "en": ("urchade/gliner_multi_pii-v1", "model-en"),
}

parser = argparse.ArgumentParser()
parser.add_argument("--lang", choices=sorted(MODELS), default="ja", help="which PII model to install")
parser.add_argument("out_dir", nargs="?", default=None, help="default: ~/.local/share/noexfil/<model dir>")
args = parser.parse_args()

repo, default_dir_name = MODELS[args.lang]
out = os.path.expanduser(args.out_dir or f"~/.local/share/noexfil/{default_dir_name}")
os.makedirs(out, exist_ok=True)

with tempfile.TemporaryDirectory() as tmp:
    GLiNER.from_pretrained(repo, max_width=25).export_to_onnx(tmp)
    quantize_dynamic(f"{tmp}/model.onnx", f"{out}/model.onnx",
                     op_types_to_quantize=["Gather"], weight_type=QuantType.QUInt8)
for f in ("tokenizer.json", "gliner_config.json"):
    shutil.copy(hf_hub_download(repo, f), f"{out}/{f}")
print(f"{args.lang} model ({repo}) written to", out)
if args.lang != "ja":
    print(f"run noexfil with --model-dir {out} (or set $NOEXFIL_MODEL_DIR) to use it")
