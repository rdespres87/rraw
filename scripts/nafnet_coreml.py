"""CoreML pipeline helper for NAFNet-SIDD (megvii-research/NAFNet)."""
from __future__ import annotations

import importlib.util
import sys
import types
from pathlib import Path
from typing import Any

import torch
import torch.nn as nn
import torch.nn.functional as F


def _ensure_pkg(name: str, path: Path) -> None:
    if name not in sys.modules:
        stub = types.ModuleType(name)
        stub.__path__ = [str(path)]
        sys.modules[name] = stub


def _load_module(name: str, file_path: Path) -> types.ModuleType:
    spec = importlib.util.spec_from_file_location(name, file_path)
    if spec is None or spec.loader is None:
        raise ImportError(f"Cannot load module {name} from {file_path}")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


class LinearSrgbNAFNetWrapper(nn.Module):
    """Wraps NAFNet with linear-EDR -> sRGB -> denoise -> linear-EDR conversion."""

    def __init__(self, net: nn.Module) -> None:
        super().__init__()
        self.net = net

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        x_pos = torch.clamp(x, min=0.0)
        excess = torch.clamp(x_pos - 1.0, min=0.0)
        base = torch.clamp(x_pos, max=1.0)
        srgb_in = torch.pow(torch.clamp(base, min=1e-6), 1.0 / 2.2)
        # Shift into NAFNet's stable [0.15, 0.85] sRGB range (prevents LayerNorm2d
        # instability on near-black shadows) and reflect-pad 504->512 (avoids
        # NAFNet's internal zero-padding at bottom/right tile borders).
        s_scaled = 0.15 + 0.70 * srgb_in
        s_pad = F.pad(s_scaled, (0, 8, 0, 8), mode="reflect")
        y_pad = self.net(s_pad)[:, :, :504, :504]
        srgb_out = torch.clamp((y_pad - 0.15) / 0.70, min=1e-6, max=1.0)
        return torch.pow(srgb_out, 2.2) + excess


def _build_nafnet_wrapper(
    nafnet_repo: Path,
    weights_path: Path,
    width: int,
    middle_blk_num: int,
    enc_blk_nums: list[int],
    dec_blk_nums: list[int],
) -> nn.Module:
    """Build a trace-ready NAFNet wrapper for Rraw's [1,3,504,504] CoreML pipeline."""
    if not nafnet_repo.is_dir():
        raise FileNotFoundError(f"NAFNet repo directory not found: {nafnet_repo}")
    if not weights_path.is_file():
        raise FileNotFoundError(f"NAFNet weights file not found: {weights_path}")

    archs_dir = nafnet_repo / "basicsr" / "models" / "archs"
    _ensure_pkg("basicsr", nafnet_repo / "basicsr")
    _ensure_pkg("basicsr.utils", nafnet_repo / "basicsr" / "utils")
    sys.modules["basicsr.utils"].get_root_logger = lambda *args, **kwargs: None  # type: ignore[attr-defined]
    _ensure_pkg("basicsr.models", nafnet_repo / "basicsr" / "models")
    _ensure_pkg("basicsr.models.archs", archs_dir)

    arch_util = _load_module("basicsr.models.archs.arch_util", archs_dir / "arch_util.py")
    _load_module("basicsr.models.archs.local_arch", archs_dir / "local_arch.py")
    nafnet_mod = _load_module("basicsr.models.archs.NAFNet_arch", archs_dir / "NAFNet_arch.py")
    NAFNet = nafnet_mod.NAFNet
    LayerNorm2d = arch_util.LayerNorm2d

    # Monkey-patch LayerNorm2d.forward with a trace-friendly pure-PyTorch
    # implementation (avoids LayerNormFunction.apply which breaks torch.jit.trace).
    def _traceable_layernorm2d_forward(
        self: nn.Module, x: torch.Tensor
    ) -> torch.Tensor:
        mu = x.mean(dim=1, keepdim=True)
        var = (x - mu).pow(2).mean(dim=1, keepdim=True)
        x_norm = (x - mu) * torch.rsqrt(var + self.eps)
        return x_norm * self.weight.view(1, -1, 1, 1) + self.bias.view(1, -1, 1, 1)

    LayerNorm2d.forward = _traceable_layernorm2d_forward  # type: ignore[assignment]

    net = NAFNet(
        img_channel=3,
        width=width,
        middle_blk_num=middle_blk_num,
        enc_blk_nums=enc_blk_nums,
        dec_blk_nums=dec_blk_nums,
    )

    ckpt: dict[str, Any] = torch.load(
        weights_path, map_location="cpu", weights_only=True
    )
    state_dict = ckpt.get("params", ckpt)
    net.load_state_dict(state_dict, strict=True)

    return LinearSrgbNAFNetWrapper(net)


def build_nafnet_sidd_wrapper(
    nafnet_repo: Path,
    weights_path: Path,
    width: int = 32,
) -> nn.Module:
    """Build a trace-ready NAFNet-SIDD denoiser wrapper."""
    return _build_nafnet_wrapper(
        nafnet_repo=nafnet_repo,
        weights_path=weights_path,
        width=width,
        middle_blk_num=12,
        enc_blk_nums=[2, 2, 4, 8],
        dec_blk_nums=[2, 2, 2, 2],
    )


def build_nafnet_reds_wrapper(
    nafnet_repo: Path,
    weights_path: Path,
    width: int = 64,
) -> nn.Module:
    """Build a trace-ready NAFNet-REDS deblurring/sharpening wrapper."""
    return _build_nafnet_wrapper(
        nafnet_repo=nafnet_repo,
        weights_path=weights_path,
        width=width,
        middle_blk_num=1,
        enc_blk_nums=[1, 1, 1, 28],
        dec_blk_nums=[1, 1, 1, 1],
    )
