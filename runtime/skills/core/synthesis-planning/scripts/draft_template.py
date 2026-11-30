from common import execute, output_parser, write_json


def run():
    parser = output_parser("Create a conditional preparation-plan template for a candidate")
    parser.add_argument("--candidate-id", required=True)
    parser.add_argument("--origin", choices=["database", "generated"], required=True)
    args = parser.parse_args()
    plan = {"schema_version": 1, "candidate_id": args.candidate_id, "origin_type": args.origin,
            "route_basis": "hypothesis", "precursors": [], "steps": [], "parameters": [], "equipment": [],
            "verification": [], "decision_criteria": [], "limitations": ["Evidence and facility constraints have not been supplied."]}
    write_json(args.out_dir / "plan-template.json", plan)
    return {"status": "partial", "plan": plan}


if __name__ == "__main__":
    raise SystemExit(execute(run))
