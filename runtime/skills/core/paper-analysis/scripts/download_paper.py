import argparse
from pathlib import Path

from common import operation_output_dir, workspace_path, RESULTS_ROOT, execute, write_bytes
from http_client import request


def run():
    output_path = operation_output_dir() / "paper.pdf"
    parser = argparse.ArgumentParser(description="Download a public paper from an explicit URL", allow_abbrev=False)
    parser.add_argument("--url", required=True)
    parser.add_argument("--public-only", action="store_true")
    parser.add_argument("--output", type=Path, default=output_path, help="Output file inside workspace results")
    args = parser.parse_args()
    args.output = workspace_path(args.output, output=True)
    data = request(args.url, raw=True, public_only=args.public_only)
    if args.output.suffix.lower() == ".pdf" and not data.startswith(b"%PDF-"):
        raise ValueError("The URL did not return a PDF")
    path = write_bytes(args.output, data)
    return {"status": "completed", "file": str(path.resolve()), "bytes": len(data)}


if __name__ == "__main__":
    raise SystemExit(execute(run))
