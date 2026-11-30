"""Verify the local AI4Kappa checkpoints."""
import argparse
import hashlib
from pathlib import Path

from common import execute


ASSETS = {
    "Bulk modulus (GPa)-pre-trained.pth.tar": "bfc8eb09e819ec307a0420b3b37bae64cac657474ba04a219126adda80a33ea7",
    "Shear modulus (GPa)-pre-trained.pth.tar": "3a7366e13cc1640d6f06078dd45b5eea14a41c3b081726a1ae09a08734acb83b",
    "atom_init.json": "cb90bd2257dbf8cfc4e6b2b6d4348d4616e8e9680f1339b1461137032e0f1894",
}


def run():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--model-dir", type=Path, default=Path(__file__).resolve().parents[1] / "models")
    args = parser.parse_args()
    files = []
    for name, expected in ASSETS.items():
        path = args.model_dir / name
        if not path.is_file():
            raise FileNotFoundError(f"Local AI4Kappa asset missing: {path}")
        with path.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
                raise ValueError(f"AI4Kappa SHA-256 mismatch: {path}")
        files.append(str(path.resolve()))
    return {"status": "ready", "models": files}


if __name__ == "__main__":
    raise SystemExit(execute(run))
