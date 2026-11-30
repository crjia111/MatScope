from pathlib import Path
from common import execute, output_parser, read_json, write_json, file_identity
from planning import check_plan


def run():
    parser = output_parser("Check a preparation proposal and its full-text evidence")
    parser.add_argument("--plan", type=Path, required=True)
    parser.add_argument("--evidence", type=Path, required=True)
    args = parser.parse_args()
    result = check_plan(read_json(args.plan), read_json(args.evidence))
    result["inputs"] = {"plan": file_identity(args.plan), "evidence": file_identity(args.evidence)}
    write_json(args.out_dir / "checked-plan.json", result)
    return result


if __name__ == "__main__":
    raise SystemExit(execute(run))
