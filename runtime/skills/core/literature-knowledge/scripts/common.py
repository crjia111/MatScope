"""Small file and CLI helpers bundled inside each independent skill."""
import argparse
import csv
from contextlib import nullcontext, redirect_stdout
import json
import os
import sys
from pathlib import Path
from tempfile import NamedTemporaryFile


PROJECT_ROOT = Path(os.environ.get("SCIMESH_WORKSPACE_ROOT", os.getcwd())).resolve()
RESULTS_ROOT = PROJECT_ROOT / "results"


def workspace_path(path, *, output=False):
    target = (PROJECT_ROOT / Path(path)).resolve()
    boundary = RESULTS_ROOT.resolve() if output else PROJECT_ROOT
    if not target.is_relative_to(PROJECT_ROOT) or not boundary.is_relative_to(PROJECT_ROOT) or not target.is_relative_to(boundary) or (output and target == boundary):
        raise ValueError("Path must stay inside the current workspace" + (" results directory" if output else ""))
    return target


def file_identity(path):
    target = workspace_path(path)
    import hashlib
    with target.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return {"path": target.relative_to(PROJECT_ROOT).as_posix(), "sha256": digest}
CATEGORY = "paper-search"


def operation_output_dir():
    explicit = os.environ.get("SCIMESH_OUTPUT_DIR")
    for pos, value in enumerate(sys.argv):
        if value == "--out-dir" and pos + 1 < len(sys.argv):
            explicit = sys.argv[pos + 1]
        elif value.startswith("--out-dir="):
            explicit = value.split("=", 1)[1]
    if explicit:
        return workspace_path(explicit, output=True)
    operation = Path(sys.argv[0]).stem
    if CATEGORY == "simulation" and "--input" in sys.argv:
        position = sys.argv.index("--input") + 1
        if position < len(sys.argv):
            source = Path(sys.argv[position])
            parent = source.parent.name
            operation += "-" + (parent + "-" if parent not in ("", ".") else "") + source.stem
    return workspace_path(RESULTS_ROOT / CATEGORY / operation, output=True)


class FixedOutputDir(argparse.Action):
    """Honor an output directory after checking the workspace boundary."""

    def __call__(self, parser, namespace, values, option_string=None):
        setattr(namespace, self.dest, workspace_path(values, output=True))


def output_parser(description):
    parser = argparse.ArgumentParser(description=description, allow_abbrev=False)
    parser.add_argument("--out-dir", type=Path, action=FixedOutputDir,
                        default=operation_output_dir(), help="Output directory inside workspace results")
    return parser


def redact(text):
    for key, value in os.environ.items():
        if value and len(value) >= 4 and any(part in key.upper() for part in ("KEY", "TOKEN", "SECRET", "PASSWORD")):
            text = text.replace(value, "[redacted]")
    return text


def require_range(value, low, high, name):
    if not low <= value <= high:
        raise ValueError(f"{name} must be between {low} and {high}")
    return value


def read_json(path):
    return json.loads(workspace_path(path).read_text(encoding="utf-8-sig"))


def write_bytes(path, content):
    path = workspace_path(path, output=True)
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = None
    try:
        with NamedTemporaryFile(dir=path.parent, delete=False) as handle:
            temporary = Path(handle.name)
            handle.write(content)
        os.replace(temporary, path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)
    return path


def write_text(path, content):
    return write_bytes(path, redact(content).encode("utf-8"))


def write_json(path, value):
    return write_text(path, json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False) + "\n")


def write_csv(path, rows, fields=None):
    from io import StringIO

    fields = fields or list(dict.fromkeys(k for row in rows for k in row))
    buffer = StringIO(newline="")
    writer = csv.DictWriter(buffer, fieldnames=fields, extrasaction="ignore")
    writer.writeheader()
    for row in rows:
        writer.writerow({
            field: json.dumps(value, ensure_ascii=False) if isinstance(value, (list, dict)) else value
            for field, value in row.items()
        })
    return write_text(path, buffer.getvalue())


def _save_result(result):
    if not isinstance(result, dict):
        return result
    output = operation_output_dir()
    path = output / "result.json"
    payload = dict(result)
    payload["execution_context"] = {"workflow_id": os.getenv("SCIMESH_WORKFLOW_ID"),
                                    "task_id": os.getenv("SCIMESH_TASK_ID"),
                                    "run_id": os.getenv("SCIMESH_RUN_ID")}
    payload.setdefault("result_file", str(path.resolve()))
    write_json(path, payload)
    return payload


def execute(task):
    try:
        logging = nullcontext() if any(arg in {"-h", "--help"} for arg in sys.argv[1:]) else redirect_stdout(sys.stderr)
        with logging:
            result = _save_result(task())
        print(redact(json.dumps(result, ensure_ascii=True, allow_nan=False)))
        return {"partial": 3, "failed": 1}.get(result.get("status"), 0)
    except Exception as exc:
        failure = {"status": "failed", "error": redact(str(exc))}
        try:
            _save_result(failure)
        except Exception:
            pass
        print(redact(f"{type(exc).__name__}: {exc}"), file=sys.stderr)
        print(json.dumps(failure, ensure_ascii=True))
        return 1

