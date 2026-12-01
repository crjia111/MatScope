"""Resolve the local AI4Kappa checkpoints for this skill."""
import hashlib
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
ASSETS = {
    "Bulk modulus (GPa)-pre-trained.pth.tar": "bfc8eb09e819ec307a0420b3b37bae64cac657474ba04a219126adda80a33ea7",
    "Shear modulus (GPa)-pre-trained.pth.tar": "3a7366e13cc1640d6f06078dd45b5eea14a41c3b081726a1ae09a08734acb83b",
    "atom_init.json": "cb90bd2257dbf8cfc4e6b2b6d4348d4616e8e9680f1339b1461137032e0f1894",
}


def architecture():
    import platform
    import sysconfig
    return (platform.machine() or sysconfig.get_platform().removeprefix("win-")).lower()


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def option(args, name):
    for pos, value in enumerate(args):
        if value == name and pos + 1 < len(args):
            return args[pos + 1]
        if value.startswith(name + "="):
            return value.split("=", 1)[1]
    return None


def prepare(cache, config, kind, args, env, repair):
    if kind == "matter-transport":
        model = ROOT.parent / "structure-optimization" / "models" / "mattersim-v1.0.0-1M.pth"
        expected = "28b0b0b0f13efefee06b47ea4c9105a26bd3e2c8396da193430da96b3b49a8be"
        if not model.is_file() or digest(model) != expected:
            return ["The pinned MatterSim asset in structure-optimization is missing or changed"], []
        return [], ["--model-path", str(model)]
    if kind != "kappa":
        return [], []
    model_dir = Path(option(args, "--model-dir") or ROOT / "models").expanduser().resolve()
    failures = []
    for name, expected in ASSETS.items():
        target = Path(option(args, "--atom-init") if name == "atom_init.json" and option(args, "--atom-init") else model_dir / name)
        if not target.is_file():
            failures.append(f"Local AI4Kappa asset missing: {target}")
        elif digest(target) != expected:
            failures.append(f"AI4Kappa SHA-256 mismatch: {target}")
    if failures:
        return failures, []
    extra = ["--model-dir", str(model_dir)]
    if option(args, "--atom-init"):
        extra += ["--atom-init", str(Path(option(args, "--atom-init")).expanduser().resolve())]
    return [], extra
