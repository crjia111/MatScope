"""Publish an authored report or package an existing delivery."""
from pathlib import Path

from common import execute, file_identity, output_parser
from report_delivery import attachment_name, checked_bytes, package, publish


def run():
    parser = output_parser(__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--input", type=Path)
    source.add_argument("--report-json", type=Path)
    parser.add_argument("--attachment", type=Path, action="append", default=[])
    parser.add_argument("--evidence", type=Path, action="append", default=[])
    parser.add_argument("--status", choices=("completed", "partial"), default="completed")
    parser.add_argument("--bundle", action="store_true")
    args = parser.parse_args()
    if args.report_json:
        if args.attachment or args.evidence:
            parser.error("A report archive uses only the existing delivery manifest")
        archive = package(args.report_json, args.out_dir)
        return {"status": "completed", "archive": archive, "delivery_files": [archive]}
    attachments = {}
    inputs = [file_identity(path) for path in [args.input, *args.attachment, *args.evidence]]
    for path, identity in zip(args.attachment, inputs[1:1 + len(args.attachment)]):
        name = path.parent.name + "/" + path.name
        if not attachment_name(name) or name in attachments:
            raise ValueError("Attachments must have unique names in figures/ or structures/")
        attachments[name] = checked_bytes(identity)
    for name, data in attachments.items():
        if name.endswith(".cif") and name[:-4] + "_pymatgen.json" in attachments:
            import json
            from pymatgen.core import Structure

            cif = Structure.from_str(data.decode("utf-8-sig"), fmt="cif")
            structure = Structure.from_dict(json.loads(attachments[name[:-4] + "_pymatgen.json"]))
            if structure != cif:
                raise ValueError("The CIF and Pymatgen attachment must describe the same structure")
    text = checked_bytes(inputs[0]).decode("utf-8-sig")
    result = {"schema_version": 1, "status": args.status, "inputs": inputs}
    evidence = {"status": args.status, "inputs": inputs}
    return publish(args.out_dir, text, result, evidence, attachments, bundle=args.bundle)


if __name__ == "__main__":
    raise SystemExit(execute(run))
