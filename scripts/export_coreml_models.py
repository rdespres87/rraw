#!/usr/bin/env python3
"""
Builds and compiles a lightweight 504x504 FP16 CoreML denoiser (`denoise_cfa.mlmodelc`)
and writes `models_manifest.json` with SHA-256 verification for `rraw-coreml`.

Requirements (macOS Apple Silicon):
    pip install torch coremltools
    xcrun coremlcompiler (Xcode Command Line Tools)
"""

from __future__ import annotations

import hashlib
import json
import shutil
import subprocess
from pathlib import Path

try:
    import coremltools as ct
    import torch
    import torch.nn as nn
except ImportError as exc:
    raise SystemExit(
        f"Missing dependency ({exc}). Create an isolated venv and install dependencies:\n"
        "  python3 -m venv ~/.rraw-coreml-venv\n"
        "  source ~/.rraw-coreml-venv/bin/activate\n"
        "  pip install --upgrade pip torch coremltools\n"
        "  python3 scripts/export_coreml_models.py"
    ) from exc


class ResidualTileDenoiser(nn.Module):
    """Lightweight residual CNN for 504x504 stabilized single-plane tiles."""

    def __init__(self, channels: int = 16) -> None:
        super().__init__()
        self.net = nn.Sequential(
            nn.Conv2d(1, channels, kernel_size=3, padding=1),
            nn.GELU(),
            nn.Conv2d(channels, channels, kernel_size=3, padding=1),
            nn.GELU(),
            nn.Conv2d(channels, 1, kernel_size=3, padding=1),
        )
        # Initialize final layer near zero so untrained weights act as a gentle residual pass
        nn.init.zeros_(self.net[-1].weight)
        nn.init.zeros_(self.net[-1].bias)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        return x - 0.15 * self.net(x)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> None:
    out_dir = Path.home() / "Library" / "Application Support" / "rraw" / "models"
    out_dir.mkdir(parents=True, exist_ok=True)

    model = ResidualTileDenoiser().eval()
    example = torch.zeros((1, 1, 504, 504), dtype=torch.float32)
    traced = torch.jit.trace(model, example)

    mlmodel = ct.convert(
        traced,
        inputs=[ct.TensorType(name="input", shape=example.shape)],
        outputs=[ct.TensorType(name="output")],
        compute_precision=ct.precision.FLOAT16,
        compute_units=ct.ComputeUnit.CPU_AND_NE,
        minimum_deployment_target=ct.target.macOS14,
    )

    mlpackage_path = out_dir / "denoise_cfa.mlpackage"
    mlmodel.save(str(mlpackage_path))

    compiled_dir = out_dir / "denoise_cfa.mlmodelc"
    if compiled_dir.exists():
        shutil.rmtree(compiled_dir)

    if shutil.which("coremlcompiler"):
        subprocess.run(
            ["coremlcompiler", "compile", str(mlpackage_path), str(out_dir)],
            check=True,
        )
    else:
        # Compile directly via CoreML.framework (works without full Xcode.app)
        temp_compiled = Path(mlmodel.get_compiled_model_path())
        shutil.copytree(temp_compiled, compiled_dir)
    payload = compiled_dir / "model.mil"
    if not payload.is_file():
        payload = compiled_dir / "coremldata.bin"

    manifest_path = out_dir / "models_manifest.json"
    manifest: dict[str, dict[str, str]] = {}
    if manifest_path.is_file():
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    manifest["denoise_cfa"] = {"sha256": sha256_file(payload)}
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Compiled {compiled_dir} and updated {manifest_path}")


if __name__ == "__main__":
    main()
