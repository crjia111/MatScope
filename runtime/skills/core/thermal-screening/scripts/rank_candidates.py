from pathlib import Path
from common import execute, file_identity, output_parser, read_json, write_csv, write_json
from screening import screen


def run():
    parser = output_parser("Check and rank candidate predictions against a 300 K lattice-conductivity target")
    parser.add_argument("--manifest", type=Path, required=True)
    args = parser.parse_args()
    result = screen(read_json(args.manifest))
    if result["schema_version"] == 2:
        result["manifest"] = file_identity(args.manifest)
    write_json(args.out_dir / "screening.json", result)
    write_csv(args.out_dir / "comparison.csv", result["candidates"])
    return result


if __name__ == "__main__":
    raise SystemExit(execute(run))
