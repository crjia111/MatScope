"""Run one MatScope operation from this skill's project environment."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

from runtime_assets import option, prepare
from common import PROJECT_ROOT, workspace_path, write_json, write_text, operation_output_dir, read_json, redact

SCRIPTS = Path(__file__).resolve().parent
ROOT = SCRIPTS.parent
VENV_PYTHON = PROJECT_ROOT / ".venv" / (
    "Scripts/python.exe" if os.name == "nt" else "bin/python"
)
CONFIG = json.loads((ROOT / "references/runtime.json").read_text(encoding="utf8"))

PROBES = {
    "pdf": "import pypdf, fontTools",
    "docx": "from docx import Document",
    "documents": "import pypdf, fontTools, docx",
    "materials": "from pymatgen.core import Structure",
    "ase": "from ase.io import read",
    "crystal": "import torch, scipy, pandas; from pymatgen.core import Structure; assert torch.ones(1).item()==1",
    "matter": "from mattersim.forcefield import MatterSimCalculator; from mattersim.datasets.utils import threebody_indices; import phonopy, seekpath, matplotlib",
    "chroma": "import chromadb, pypdf, docx",
}


def document_profile(args):
    parser = argparse.ArgumentParser(add_help=False, allow_abbrev=False)
    parser.add_argument("--input", nargs="+", default=[])
    parser.add_argument("--papers", type=Path)
    parser.add_argument("--paper-id", nargs="+")
    options, _ = parser.parse_known_args(args)
    paths = list(options.input)
    if options.papers and options.papers.is_file():
        rows = json.loads(options.papers.read_text(encoding="utf-8-sig"))
        for row in rows.get("papers", []) if isinstance(rows, dict) else rows:
            if options.paper_id and row.get("paper_id") not in options.paper_id:
                continue
            if row.get("content_file"):
                paths.append(str(options.papers.parent / row["content_file"]))
            if row.get("pdf_url"):
                paths.append("remote.pdf")
    formats = set()
    for path in paths:
        suffix = Path(path).suffix.lower()
        if suffix == ".pdf":
            formats.add("pdf")
        elif suffix == ".docx":
            formats.add("docx")
        elif Path(path).is_file():
            with open(path, "rb") as stream:
                if stream.read(5) == b"%PDF-":
                    formats.add("pdf")
    if len(formats) > 1:
        return "documents"
    return next(iter(formats), None)


def check_python(executable, profile, device):
    if not Path(executable).is_file():
        return False
    probe = PROBES[profile]
    if device == "cuda":
        probe += "; import torch; assert torch.cuda.is_available(), 'CUDA unavailable'"
    return subprocess.run(
        [str(executable), "-B", "-c", probe],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    ).returncode == 0


def environment(profile, device):
    if not VENV_PYTHON.is_file():
        return VENV_PYTHON, [
            f"Project virtual environment missing: {VENV_PYTHON}",
            f"Install dependencies with: {VENV_PYTHON} -m pip install -r <skill>/requirements.txt",
        ]
    if device == "cuda" and profile:
        if not check_python(VENV_PYTHON, profile, device):
            return VENV_PYTHON, [
                f"Project .venv failed the {profile} capability check; install compatible dependencies into {PROJECT_ROOT / '.venv'}"
            ]
    elif profile and not check_python(VENV_PYTHON, profile, device):
        requirements = ROOT / "requirements.txt"
        return VENV_PYTHON, [
            f"Dependencies missing from project .venv; run: {VENV_PYTHON} -m pip install -r {requirements}"
        ]
    return VENV_PYTHON, []


def environment_fingerprint(python):
    if not python.is_file():
        return {"python": str(python), "available": False}
    probe = "import json,platform,importlib.metadata; print(json.dumps({'python':platform.python_version(),'platform':platform.platform(),'packages':sorted((d.metadata.get('Name',''),d.version) for d in importlib.metadata.distributions())}))"
    result = subprocess.run([str(python), "-B", "-c", probe], capture_output=True, text=True, timeout=30)
    if result.returncode:
        raise RuntimeError("Unable to record the project Python environment")
    return json.loads(result.stdout)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("action", choices=["doctor", "run"])
    parser.add_argument("operation", choices=sorted(CONFIG["operations"]))
    args = parser.parse_args(sys.argv[1:3])
    business = sys.argv[3:]
    if args.action == "doctor":
        business = [arg for arg in business if arg != "--json"]
    spec = CONFIG["operations"][args.operation]
    script = SCRIPTS / spec["script"]
    if args.action == "run" and any(v in ("-h", "--help") for v in business):
        interpreter = VENV_PYTHON if VENV_PYTHON.is_file() else Path(sys.executable)
        return subprocess.call([str(interpreter), "-B", str(script), *business])

    if args.operation in {"search-materials", "recommend-materials", "search-papers"}:
        selector = argparse.ArgumentParser(add_help=False, allow_abbrev=False)
        selector.add_argument("--sources", nargs="+", default=[])
        selector.add_argument("--mode", default="academic")
        selection, _ = selector.parse_known_args(business)
        sources = set(selection.sources)
        if not sources and selection.mode in {"general", "news"}:
            sources = {"tavily"}
        credential = {
            frozenset({"mp"}): "MP_API_KEY",
            frozenset({"tavily"}): "TAVILY_API_KEY",
        }.get(frozenset(sources))
        if credential and not os.getenv(credential):
            raise ValueError("Configure " + credential + " for the selected source")

    path_flags = {"--input", "--papers", "--manifest", "--plan", "--evidence", "--screening", "--brief", "--relaxation", "--catalog", "--index-dir", "--output", "--workflow", "--plans", "--reflection", "--known-structures", "--phonons", "--literature", "--literature-review", "--attachment", "--report-json"}
    current_flag = None
    for item in business:
        if item.startswith("--"):
            flag, _, inline = item.partition("=")
            current_flag = flag if flag in path_flags else None
            if current_flag and inline:
                workspace_path(inline, output=current_flag in {"--output", "--index-dir", "--workflow"})
        elif current_flag:
            workspace_path(item, output=current_flag in {"--output", "--index-dir", "--workflow"})
    profile = spec.get("profile")
    if profile == "by-input":
        profile = document_profile(business)
    device = option(business, "--device") or "cpu"
    env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1", PYTHONUTF8="1", SCIMESH_OPERATION=args.operation)
    python, missing = environment(profile, device)
    resources, extra = prepare(None, CONFIG, spec.get("resource"), business, env, False)
    missing += resources

    if args.action == "doctor":
        print(json.dumps({
            "status": "missing" if missing else "ready",
            "missing": missing,
            "operation": args.operation,
            "environment": environment_fingerprint(python),
        }, ensure_ascii=False))
        return 2 if missing else 0
    if missing:
        raise RuntimeError("Project .venv is not ready: " + "; ".join(missing))
    import time
    started = int(time.time() * 1000)
    result = subprocess.run([str(python), "-B", str(script), *business, *extra], env=env,
                            cwd=PROJECT_ROOT, capture_output=True, text=True, timeout=1800)
    output = operation_output_dir()
    write_text(output / "stdout.log", redact(result.stdout))
    write_text(output / "stderr.log", redact(result.stderr))
    status = "succeeded" if result.returncode == 0 else "failed"
    if result.returncode == 3:
        try:
            if read_json(output / "result.json").get("status") == "partial":
                status = "partial"
        except (OSError, ValueError):
            pass
    write_json(output / "execution.json", {"status": status,
               "run_id": os.getenv("SCIMESH_RUN_ID"), "started_at": started,
               "ended_at": int(time.time() * 1000), "exit_code": result.returncode,
               "environment": environment_fingerprint(python)})
    print(redact(result.stdout), end="")
    print(redact(result.stderr), file=sys.stderr, end="")
    return result.returncode


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        result = {"status": "blocked", "reason": redact(str(exc))}
        if sys.argv[1:2] == ["run"]:
            import time
            write_json(operation_output_dir() / "execution.json", {"status": "failed",
                       "run_id": os.getenv("SCIMESH_RUN_ID"), "ended_at": int(time.time() * 1000),
                       "reason": redact(str(exc))})
        print(
            json.dumps(result, ensure_ascii=False),
            file=sys.stdout if sys.argv[1:2] == ["doctor"] else sys.stderr,
        )
        sys.exit(3)

