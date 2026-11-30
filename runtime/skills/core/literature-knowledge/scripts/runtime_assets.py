"""Runtime checks for remote Google embedding access."""
import hashlib
import os
import platform
import sysconfig


def architecture():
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
    """Check required remote credentials; this skill has no model assets."""
    if kind == "google-embedding" and not env.get("GOOGLE_API_KEY"):
        raise ValueError("Configure GOOGLE_API_KEY for Google embedding")
    return [], []
