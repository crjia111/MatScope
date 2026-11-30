from pathlib import Path
from common import execute, output_parser, read_json, write_json
from screening import screen


def run():
    parser = output_parser("Check structure, convergence and prediction evidence without ranking")
    parser.add_argument("--manifest", type=Path, required=True)
    args = parser.parse_args()
    result = screen(read_json(args.manifest), rank=False)
    write_json(args.out_dir / "checks.json", result)
    return result


if __name__ == "__main__":
    raise SystemExit(execute(run))
