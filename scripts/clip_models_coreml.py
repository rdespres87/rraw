#!/usr/bin/env python3
"""
Dual-encoder Multilingual CLIP CoreML wrappers for Rraw:
- Image encoder (`mobile_clip.mlmodelc`): `openai/clip-vit-base-patch32` ([1, 3, 256, 256] -> [1, 512])
- Multilingual text encoder (`mobile_clip_text.mlmodelc`):
  `sentence-transformers/clip-ViT-B-32-multilingual-v1` ([1, 128] -> [1, 512])
- WordPiece vocabulary (`mobile_clip_vocab.txt`) for pure-Rust tokenization.
"""

from __future__ import annotations

from pathlib import Path
import shutil

import torch
import torch.nn as nn
import torch.nn.functional as F

VISION_MODEL_ID = "openai/clip-vit-base-patch32"
TEXT_MODEL_ID = "sentence-transformers/clip-ViT-B-32-multilingual-v1"
CLIP_EMBED_DIM = 512
CLIP_IMAGE_SIZE = 256
CLIP_MAX_SEQ_LEN = 64


class ClipVisionEncoderWrapper(nn.Module):
    """Wraps CLIP Vision backbone to accept [1, 3, 256, 256] RGB in [0, 1] and output L2-normalized [1, 512]."""

    def __init__(self, vision_model: nn.Module) -> None:
        super().__init__()
        self.vision_model = vision_model
        mean = torch.tensor([0.48145466, 0.4578275, 0.40821073]).view(1, 3, 1, 1)
        std = torch.tensor([0.26862954, 0.26130258, 0.27577711]).view(1, 3, 1, 1)
        self.register_buffer("mean", mean)
        self.register_buffer("std", std)

    def forward(self, image: torch.Tensor) -> torch.Tensor:
        resized = F.interpolate(image, size=(224, 224), mode="bilinear", align_corners=False)
        normalized = (resized - self.mean) / self.std
        embeds = self.vision_model(pixel_values=normalized).image_embeds
        return F.normalize(embeds, p=2, dim=-1)


class ClipMultilingualTextWrapper(nn.Module):
    """Wraps Multilingual DistilBERT + 512-D projection to accept [1, 128] Float32 (ids + mask)."""

    def __init__(self, encoder: nn.Module, projection: nn.Linear) -> None:
        super().__init__()
        self.encoder = encoder
        self.projection = projection

    def forward(self, tokens_and_mask: torch.Tensor) -> torch.Tensor:
        input_ids = tokens_and_mask[:, :CLIP_MAX_SEQ_LEN].long()
        attention_mask = tokens_and_mask[:, CLIP_MAX_SEQ_LEN:].long()
        outputs = self.encoder(input_ids=input_ids, attention_mask=attention_mask)
        token_embeddings = outputs.last_hidden_state
        mask_expanded = attention_mask.unsqueeze(-1).float()
        summed = torch.sum(token_embeddings * mask_expanded, dim=1)
        counts = torch.clamp(mask_expanded.sum(dim=1), min=1e-9)
        pooled = summed / counts
        projected = self.projection(pooled)
        return F.normalize(projected, p=2, dim=-1)


def build_clip_vision_wrapper(model_id: str = VISION_MODEL_ID) -> nn.Module:
    """Loads pretrained CLIP Vision model with 512-D projection."""
    from transformers import CLIPVisionModelWithProjection

    vision = CLIPVisionModelWithProjection.from_pretrained(model_id)
    vision.eval()
    return ClipVisionEncoderWrapper(vision).eval()


def build_clip_text_wrapper(
    out_dir: Path,
    model_id: str = TEXT_MODEL_ID,
) -> nn.Module:
    """Loads pretrained Multilingual DistilBERT text encoder, 2_Dense projection, and saves vocab."""
    from huggingface_hub import hf_hub_download
    from transformers import AutoModel, AutoTokenizer

    tokenizer = AutoTokenizer.from_pretrained(model_id)
    saved_paths = tokenizer.save_vocabulary(str(out_dir))
    vocab_dst = out_dir / "mobile_clip_vocab.txt"
    for src in saved_paths:
        src_path = Path(src)
        if src_path.name.endswith("vocab.txt"):
            shutil.move(str(src_path), str(vocab_dst))
            break

    encoder = AutoModel.from_pretrained(model_id)
    encoder.eval()
    hidden_size = int(encoder.config.hidden_size)
    projection = nn.Linear(hidden_size, CLIP_EMBED_DIM, bias=False)

    dense_bin = hf_hub_download(repo_id=model_id, filename="2_Dense/pytorch_model.bin")
    state = torch.load(dense_bin, map_location="cpu", weights_only=True)
    if "linear.weight" in state:
        projection.weight.data.copy_(state["linear.weight"])
    elif "weight" in state:
        projection.weight.data.copy_(state["weight"])
    projection.eval()

    return ClipMultilingualTextWrapper(encoder, projection).eval()
