"""Verify the local MatterSim checkpoint."""
import argparse
import hashlib
from pathlib import Path

from common import execute


NAME = "mattersim-v1.0.0-1M.pth"
SHA256 = "28b0b0b0f13efefee06b47ea4c9105a26bd3e2c8396da193430da96b3b49a8be"


def run():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--model-dir", type=Path, default=Path(__file__).resolve().parents[1] / "models")
    args = parser.parse_args()
    path = args.model_dir / NAME
    if not path.is_file():
        raise FileNotFoundError(f"Local MatterSim model missing: {path}")
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != SHA256:
            raise ValueError(f"MatterSim SHA-256 mismatch: {path}")
    return {"status": "ready", "model": str(path.resolve())}


if __name__ == "__main__":
    raise SystemExit(execute(run))
