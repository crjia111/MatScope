import argparse
from pathlib import Path

from common import operation_output_dir, workspace_path, RESULTS_ROOT, execute, write_csv
from literature.catalog import read_catalog


def run():
    output_path = operation_output_dir() / "papers.csv"
    parser = argparse.ArgumentParser(description="Export a saved paper catalog as CSV", allow_abbrev=False)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--output", type=Path, default=output_path, help="Output file inside workspace results")
    parser.add_argument("--fields", nargs="+")
    args = parser.parse_args()
    args.output = workspace_path(args.output, output=True)
    records = read_catalog(args.input)
    output = write_csv(args.output, records, args.fields)
    return {"status": "completed", "rows": len(records), "csv": str(output.resolve())}


if __name__ == "__main__":
    raise SystemExit(execute(run))
