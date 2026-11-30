"""Resolve the local CrystaLLM checkpoint for this skill."""
import hashlib
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
MODEL_NAME = "ckpt.pt"
MODEL_SHA256 = "eeaa5ccb6597da856dfd5007bccea83d40f3bfad10c8837931307fd70a9a0163"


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
    if kind != "crystal":
        return [], []
    model_dir = Path(option(args, "--model-dir") or ROOT / "models").expanduser().resolve()
    model = model_dir / MODEL_NAME
    if not model.is_file():
        return [f"Local CrystaLLM model missing: {model}"], []
    if digest(model) != MODEL_SHA256:
        return [f"CrystaLLM SHA-256 mismatch: {model}"], []
    return [], ["--model-dir", str(model_dir)]
