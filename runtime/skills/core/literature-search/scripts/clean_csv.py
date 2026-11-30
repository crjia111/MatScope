import argparse
import csv
from pathlib import Path

from common import operation_output_dir, workspace_path, RESULTS_ROOT, execute, write_csv


def run():
    output_path = operation_output_dir() / "cleaned.csv"
    parser = argparse.ArgumentParser(description="Remove blank rows and unresolved paper IDs from a CSV", allow_abbrev=False)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--output", type=Path, default=output_path, help="Output file inside workspace results")
    args = parser.parse_args()
    args.output = workspace_path(args.output, output=True)
    with args.input.open(encoding="utf-8-sig", newline="") as stream:
        reader = csv.DictReader(stream)
        fields = reader.fieldnames
        rows = list(reader)
    if not fields:
        raise ValueError("CSV requires a header")
    result = [row for row in rows if any(str(value or "").strip() for value in row.values())
              and "unknown" not in str(row.get("ID", row.get("paper_id", ""))).lower()]
    if args.output:
        if args.input.resolve() == args.output.resolve():
            raise ValueError("Use a distinct output path to preserve your input")
        write_csv(args.output, result, fields)
    return {"status": "completed", "rows": len(rows), "valid": len(result),
            "removed": len(rows) - len(result)}


if __name__ == "__main__":
    raise SystemExit(execute(run))
