"""CoreML-traceable semantic and interactive SAM mask models backed by fast CNN MobileNetV3 weights."""

from __future__ import annotations

import torch
import torch.nn as nn
import torch.nn.functional as F
from torchvision.models.segmentation import (
    DeepLabV3_MobileNet_V3_Large_Weights,
    deeplabv3_mobilenet_v3_large,
)


class PretrainedSemanticSegmenter(nn.Module):
    """4-class semantic segmenter (`subject`, `sky`, `background`, `portrait`) -> `[1, 4, 256, 256]`."""

    def __init__(self, weights_path: str | None = None) -> None:
        super().__init__()
        if weights_path:
            model = deeplabv3_mobilenet_v3_large(weights=None, weights_backbone=None)
            ckpt = torch.load(weights_path, map_location="cpu", weights_only=True)
            model.load_state_dict(ckpt, strict=False)
        else:
            model = deeplabv3_mobilenet_v3_large(
                weights=DeepLabV3_MobileNet_V3_Large_Weights.DEFAULT
            )
        model.eval()
        self.backbone = model.backbone
        self.classifier = model.classifier
        self.register_buffer(
            "mean", torch.tensor([0.485, 0.456, 0.406]).view(1, 3, 1, 1)
        )
        self.register_buffer(
            "std", torch.tensor([0.229, 0.224, 0.225]).view(1, 3, 1, 1)
        )
        y_coords = torch.linspace(0.0, 1.0, 256).view(1, 1, 256, 1)
        self.register_buffer("y_coords", y_coords)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        x_clamped = torch.clamp(x, 0.0, 1.0)
        norm = (x_clamped - self.mean) / self.std
        features = self.backbone(norm)
        logits = self.classifier(features["out"])
        logits = F.interpolate(
            logits, size=x_clamped.shape[-2:], mode="bilinear", align_corners=False
        )
        probs = F.softmax(logits, dim=1)
        background_raw = probs[:, 0:1, :, :]
        subject = torch.clamp(1.0 - background_raw, 0.0, 1.0)
        background = torch.clamp(1.0 - subject, 0.0, 1.0)
        portrait = torch.clamp(probs[:, 15:16, :, :], 0.0, 1.0)

        # Sky prior on sRGB background: exposure-invariant relative luminance gate
        # + cool/neutral hue gate + vertical prior to separate overcast skies from
        # buildings and foreground terrain.
        r = x_clamped[:, 0:1, :, :]
        g = x_clamped[:, 1:2, :, :]
        b = x_clamped[:, 2:3, :, :]
        luma = 0.2126 * r + 0.7152 * g + 0.0722 * b
        img_mean_luma = luma.mean(dim=(2, 3), keepdim=True) + 1e-4
        rel_luma = luma / img_mean_luma
        luma_gate = torch.sigmoid(14.0 * (rel_luma - 0.94))
        green_excess = torch.clamp(g - 0.5 * (r + b), min=0.0)
        warm_excess = torch.clamp(r - b - 0.005, min=0.0)
        not_green = torch.clamp(1.0 - 6.0 * green_excess, 0.0, 1.0)
        not_warm = torch.clamp(1.0 - 14.0 * warm_excess, 0.0, 1.0)
        y_prior = torch.clamp(1.25 - 1.50 * self.y_coords, 0.0, 1.0)
        sky = torch.clamp(
            background * y_prior * not_green * not_warm * luma_gate, 0.0, 1.0
        )

        return torch.cat([subject, sky, background, portrait], dim=1)


class PretrainedInteractiveSamSegmenter(nn.Module):
    """Interactive prompt-guided object segmenter (`[1, 5, 256, 256]` -> `[1, 1, 256, 256]`)."""

    def __init__(self, weights_path: str | None = None) -> None:
        super().__init__()
        if weights_path:
            model = deeplabv3_mobilenet_v3_large(weights=None, weights_backbone=None)
            ckpt = torch.load(weights_path, map_location="cpu", weights_only=True)
            model.load_state_dict(ckpt, strict=False)
        else:
            model = deeplabv3_mobilenet_v3_large(
                weights=DeepLabV3_MobileNet_V3_Large_Weights.DEFAULT
            )
        model.eval()
        self.backbone = model.backbone
        self.classifier = model.classifier
        self.register_buffer(
            "mean", torch.tensor([0.485, 0.456, 0.406]).view(1, 3, 1, 1)
        )
        self.register_buffer(
            "std", torch.tensor([0.229, 0.224, 0.225]).view(1, 3, 1, 1)
        )

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        rgb = torch.clamp(x[:, 0:3, :, :], 0.0, 1.0)
        pos_map = torch.clamp(x[:, 3:4, :, :], 0.0, 1.0)
        neg_map = torch.clamp(x[:, 4:5, :, :], 0.0, 1.0)

        norm = (rgb - self.mean) / self.std
        feat = self.classifier(self.backbone(norm)["out"])
        feat_up = F.interpolate(
            feat, size=(64, 64), mode="bilinear", align_corners=False
        )
        feat_norm = F.softmax(feat_up, dim=1)

        rgb_64 = F.interpolate(rgb, size=(64, 64), mode="bilinear", align_corners=False)
        pos_64 = F.interpolate(
            pos_map, size=(64, 64), mode="bilinear", align_corners=False
        )
        neg_64 = F.interpolate(
            neg_map, size=(64, 64), mode="bilinear", align_corners=False
        )

        pos_w64 = pos_64 * pos_64
        pos_sum64 = pos_w64.sum(dim=(2, 3), keepdim=True) + 1e-5
        pos_proto = F.normalize(
            (feat_norm * pos_w64).sum(dim=(2, 3), keepdim=True) / pos_sum64,
            dim=1,
            eps=1e-6,
        )
        pos_rgb = (rgb_64 * pos_w64).sum(dim=(2, 3), keepdim=True) / pos_sum64
        sim_pos_64 = (feat_norm * pos_proto).sum(dim=1, keepdim=True)
        rgb_dist_pos = ((rgb_64 - pos_rgb) ** 2).sum(dim=1, keepdim=True)

        neg_w64 = neg_64 * neg_64
        neg_sum64 = neg_w64.sum(dim=(2, 3), keepdim=True) + 1e-5
        has_neg = torch.clamp(neg_w64.sum(dim=(2, 3), keepdim=True) * 10.0, 0.0, 1.0)
        neg_proto = F.normalize(
            (feat_norm * neg_w64).sum(dim=(2, 3), keepdim=True) / neg_sum64,
            dim=1,
            eps=1e-6,
        )
        sim_neg_64 = (feat_norm * neg_proto).sum(dim=1, keepdim=True) * has_neg

        logits_64 = (
            4.5 * sim_pos_64
            - 3.5 * sim_neg_64
            - 8.0 * rgb_dist_pos
            + 3.5 * pos_64
            - 5.5 * neg_64
            - 1.0
        )
        probs = torch.sigmoid(
            F.interpolate(
                logits_64, size=x.shape[-2:], mode="bilinear", align_corners=False
            )
        )
        return torch.clamp(probs, 0.0, 1.0)
