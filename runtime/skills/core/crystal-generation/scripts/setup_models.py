"""Verify the local CrystaLLM checkpoint."""
import argparse
import hashlib
from pathlib import Path

from common import execute


NAME = "ckpt.pt"
SHA256 = "eeaa5ccb6597da856dfd5007bccea83d40f3bfad10c8837931307fd70a9a0163"


def run():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--model-dir", type=Path, default=Path(__file__).resolve().parents[1] / "models")
    args = parser.parse_args()
    path = args.model_dir / NAME
    if not path.is_file():
        raise FileNotFoundError(f"Local CrystaLLM model missing: {path}")
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != SHA256:
            raise ValueError(f"CrystaLLM SHA-256 mismatch: {path}")
    return {"status": "ready", "model": str(path.resolve())}


if __name__ == "__main__":
    raise SystemExit(execute(run))
