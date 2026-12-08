#!/usr/bin/env python3
"""
Builds and compiles 504x504 FP16 CoreML denoisers (`denoise_cfa.mlmodelc` [1,1,504,504]
and `denoise_rgb.mlmodelc` [1,3,504,504]) and writes `models_manifest.json` with SHA-256
verification for `rraw-coreml`.

Requirements (macOS Apple Silicon):
    pip install torch coremltools
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

try:
    import coremltools as ct
    import numpy as np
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


class DefaultSmoothTileDenoiser(nn.Module):
    """Deterministic 3x3 Gaussian-residual denoiser when no external weights are supplied."""

    def __init__(self, in_channels: int = 1) -> None:
        super().__init__()
        self.blur = nn.Conv2d(
            in_channels,
            in_channels,
            kernel_size=3,
            padding=1,
            groups=in_channels,
            bias=False,
        )
        k = torch.tensor([[1.0, 2.0, 1.0], [2.0, 4.0, 2.0], [1.0, 2.0, 1.0]]) / 16.0
        self.blur.weight.data = k.view(1, 1, 3, 3).repeat(in_channels, 1, 1, 1)
        self.blur.weight.requires_grad_(False)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        return 0.65 * x + 0.35 * self.blur(x)


class DefaultTileSharpener(nn.Module):
    """Deterministic 3x3 unsharp-residual sharpener when no external weights are supplied."""

    def __init__(self, in_channels: int = 3) -> None:
        super().__init__()
        self.blur = nn.Conv2d(
            in_channels,
            in_channels,
            kernel_size=3,
            padding=1,
            groups=in_channels,
            bias=False,
        )
        k = torch.tensor([[1.0, 2.0, 1.0], [2.0, 4.0, 2.0], [1.0, 2.0, 1.0]]) / 16.0
        self.blur.weight.data = k.view(1, 1, 3, 3).repeat(in_channels, 1, 1, 1)
        self.blur.weight.requires_grad_(False)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        return torch.clamp(x + 0.35 * (x - self.blur(x)), min=0.0)


class ResidualTileDenoiser(nn.Module):
    """Lightweight residual CNN for 504x504 stabilized single-plane or RGB tiles."""

    def __init__(self, in_channels: int = 1, hidden_channels: int = 16) -> None:
        super().__init__()
        self.net = nn.Sequential(
            nn.Conv2d(in_channels, hidden_channels, kernel_size=3, padding=1),
            nn.GELU(),
            nn.Conv2d(hidden_channels, hidden_channels, kernel_size=3, padding=1),
            nn.GELU(),
            nn.Conv2d(hidden_channels, in_channels, kernel_size=3, padding=1),
        )
        # Initialize final layer to zero so untrained weights act as a clean identity pass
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


def export_and_compile(
    model: nn.Module,
    name: str,
    shape: tuple[int, ...],
    out_dir: Path,
    manifest: dict[str, dict[str, str]],
    input_name: str = "input",
    output_name: str = "output",
    compute_precision: object | None = None,
    example_input: torch.Tensor | None = None,
) -> None:
    model.eval()
    example = (
        example_input
        if example_input is not None
        else torch.zeros(shape, dtype=torch.float32)
    )
    traced = torch.jit.trace(model, example)

    mlmodel = ct.convert(
        traced,
        inputs=[ct.TensorType(name=input_name, shape=example.shape, dtype=np.float32)],
        outputs=[ct.TensorType(name=output_name, dtype=np.float32)],
        compute_precision=(
            compute_precision if compute_precision is not None else ct.precision.FLOAT16
        ),
        compute_units=ct.ComputeUnit.CPU_AND_NE,
        minimum_deployment_target=ct.target.macOS14,
    )

    compiled_dir = out_dir / f"{name}.mlmodelc"
    if compiled_dir.exists():
        shutil.rmtree(compiled_dir)

    if shutil.which("coremlcompiler"):
        with tempfile.TemporaryDirectory() as tmp_dir:
            mlpackage_path = Path(tmp_dir) / f"{name}.mlpackage"
            mlmodel.save(str(mlpackage_path))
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

    digest = sha256_file(payload)
    manifest[name] = {"sha256": digest, "shape": list(shape)}
    print(f"Compiled: {compiled_dir} (sha256={digest[:12]}...)")


def main() -> None:
    parser = argparse.ArgumentParser(description="Export and compile CoreML denoisers for Rraw")
    parser.add_argument(
        "--model",
        choices=["cfa", "rgb", "sharpen", "semantic", "sam", "masks", "clip", "all"],
        default="all",
        help="Which model(s) to export (default: all)",
    )
    parser.add_argument(
        "--out-dir",
        default=str(Path.home() / "Library" / "Application Support" / "rraw" / "models"),
        help="Destination directory for .mlmodelc bundles and models_manifest.json",
    )
    parser.add_argument(
        "--weights",
        default=None,
        help="Optional PyTorch .pth state_dict checkpoint to load (strict=False)",
    )
    parser.add_argument(
        "--arch",
        choices=["default", "nafnet-sidd", "nafnet-reds"],
        default="default",
        help="RGB model architecture (default: 3x3 residual; nafnet-sidd / nafnet-reds: megvii-research/NAFNet)",
    )
    parser.add_argument(
        "--nafnet-repo",
        default=str(Path(__file__).resolve().parent.parent.parent / "NAFNet"),
        help="Path to local megvii-research/NAFNet clone (used with --arch nafnet-sidd)",
    )
    parser.add_argument(
        "--nafnet-width",
        type=int,
        choices=[32, 64],
        default=32,
        help="NAFNet-SIDD channel width (32 or 64, default: 32)",
    )
    parser.add_argument(
        "--semantic-weights",
        default=None,
        help="Optional DeepLabV3-MobileNetV3 .pth checkpoint for semantic_segmenter",
    )
    parser.add_argument(
        "--sam-weights",
        default=None,
        help="Optional DeepLabV3-MobileNetV3 .pth checkpoint for sam_segmenter",
    )
    args = parser.parse_args()

    if args.arch in ("nafnet-sidd", "nafnet-reds") and args.model == "cfa":
        raise SystemExit("NAFNet only supports RGB (--model rgb, sharpen, or all).")

    out_dir = Path(args.out_dir).expanduser()
    out_dir.mkdir(parents=True, exist_ok=True)

    manifest_path = out_dir / "models_manifest.json"
    manifest: dict[str, dict[str, str]] = {}
    if manifest_path.is_file():
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        except json.JSONDecodeError:
            manifest = {}

    if args.model in ("cfa", "all"):
        if args.weights and args.model == "cfa":
            cfa_model: nn.Module = ResidualTileDenoiser(in_channels=1)
            ckpt = torch.load(args.weights, map_location="cpu", weights_only=True)
            cfa_model.load_state_dict(ckpt, strict=False)
        else:
            cfa_model = DefaultSmoothTileDenoiser(in_channels=1)
        export_and_compile(cfa_model, "denoise_cfa", (1, 1, 504, 504), out_dir, manifest)

    if args.model in ("rgb", "all"):
        if args.arch == "nafnet-sidd":
            nafnet_repo = Path(args.nafnet_repo).expanduser()
            weights_path = (
                Path(args.weights).expanduser()
                if args.weights
                else nafnet_repo
                / "experiments"
                / "pretrained_models"
                / f"NAFNet-SIDD-width{args.nafnet_width}.pth"
            )
            import sys

            scripts_dir = str(Path(__file__).resolve().parent)
            if scripts_dir not in sys.path:
                sys.path.insert(0, scripts_dir)
            from nafnet_coreml import build_nafnet_sidd_wrapper

            rgb_model: nn.Module = build_nafnet_sidd_wrapper(
                nafnet_repo, weights_path, width=args.nafnet_width
            )
        elif args.weights and args.model in ("rgb", "all"):
            rgb_model = ResidualTileDenoiser(in_channels=3)
            ckpt = torch.load(args.weights, map_location="cpu", weights_only=True)
            rgb_model.load_state_dict(ckpt, strict=False)
        else:
            rgb_model = DefaultSmoothTileDenoiser(in_channels=3)
        export_and_compile(rgb_model, "denoise_rgb", (1, 3, 504, 504), out_dir, manifest)

    if args.model in ("sharpen", "all"):
        if args.arch == "nafnet-reds":
            nafnet_repo = Path(args.nafnet_repo).expanduser()
            weights_path = (
                Path(args.weights).expanduser()
                if args.weights
                else nafnet_repo
                / "experiments"
                / "pretrained_models"
                / f"NAFNet-REDS-width{args.nafnet_width}.pth"
            )
            import sys

            scripts_dir = str(Path(__file__).resolve().parent)
            if scripts_dir not in sys.path:
                sys.path.insert(0, scripts_dir)
            from nafnet_coreml import build_nafnet_reds_wrapper

            sharpen_model: nn.Module = build_nafnet_reds_wrapper(
                nafnet_repo, weights_path, width=args.nafnet_width
            )
        else:
            sharpen_model = DefaultTileSharpener(in_channels=3)
        export_and_compile(sharpen_model, "sharpen_rgb", (1, 3, 504, 504), out_dir, manifest)

    if args.model in ("semantic", "masks", "all"):
        import sys

        scripts_dir = str(Path(__file__).resolve().parent)
        if scripts_dir not in sys.path:
            sys.path.insert(0, scripts_dir)
        from mask_models_coreml import PretrainedSemanticSegmenter

        semantic_model = PretrainedSemanticSegmenter(weights_path=args.semantic_weights)
        export_and_compile(
            semantic_model, "semantic_segmenter", (1, 3, 256, 256), out_dir, manifest
        )

    if args.model in ("sam", "masks", "all"):
        import sys

        scripts_dir = str(Path(__file__).resolve().parent)
        if scripts_dir not in sys.path:
            sys.path.insert(0, scripts_dir)
        from mask_models_coreml import PretrainedInteractiveSamSegmenter

        sam_model = PretrainedInteractiveSamSegmenter(weights_path=args.sam_weights)
        export_and_compile(sam_model, "sam_segmenter", (1, 5, 256, 256), out_dir, manifest)

    if args.model in ("clip", "all"):
        import sys

        scripts_dir = str(Path(__file__).resolve().parent)
        if scripts_dir not in sys.path:
            sys.path.insert(0, scripts_dir)
        from clip_models_coreml import build_clip_text_wrapper, build_clip_vision_wrapper

        clip_vision = build_clip_vision_wrapper()
        export_and_compile(
            clip_vision,
            "mobile_clip",
            (1, 3, 256, 256),
            out_dir,
            manifest,
            input_name="image",
            output_name="embedding",
        )
        clip_text = build_clip_text_wrapper(out_dir)
        text_example = torch.zeros((1, 128), dtype=torch.float32)
        text_example[0, 0] = 101.0
        text_example[0, 1] = 102.0
        text_example[0, 64] = 1.0
        text_example[0, 65] = 1.0
        export_and_compile(
            clip_text,
            "mobile_clip_text",
            (1, 128),
            out_dir,
            manifest,
            input_name="tokens_and_mask",
            output_name="embedding",
            compute_precision=ct.precision.FLOAT32,
            example_input=text_example,
        )

    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Manifest: {manifest_path}")


if __name__ == "__main__":
    main()
