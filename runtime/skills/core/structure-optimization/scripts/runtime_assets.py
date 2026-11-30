"""Resolve the local MatterSim checkpoint for this skill."""
import hashlib
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
MODEL_NAME = "mattersim-v1.0.0-1M.pth"
MODEL_SHA256 = "28b0b0b0f13efefee06b47ea4c9105a26bd3e2c8396da193430da96b3b49a8be"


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
    if kind != "matter":
        return [], []
    model = Path(option(args, "--model-path") or ROOT / "models" / MODEL_NAME).expanduser().resolve()
    if not model.is_file():
        return [f"Local MatterSim model missing: {model}"], []
    if digest(model) != MODEL_SHA256:
        return [f"MatterSim SHA-256 mismatch: {model}"], []
    return [], ["--model-path", str(model)]
