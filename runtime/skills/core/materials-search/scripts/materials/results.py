import math

from common import output_parser, require_range, write_json
from .cif_export import export_cif
from .query import PROVIDERS, collect

METRICS = {
    "mp": "energy_above_hull", "oqmd": "delta_e", "aflow": "enthalpy_formation_atom",
}


def rank_within_sources(records):
    # Energy above the hull and formation energies answer different questions.
    for record in records:
        field = METRICS.get(record["source"])
        value = record["metadata"].get(field) if field else None
        score = value if isinstance(value, (int, float)) and math.isfinite(value) else None
        record["ranking_metric"] = field
        record["ranking_value_eV_per_atom"] = score
    return sorted(records, key=lambda row: (
        row["source"], row["ranking_value_eV_per_atom"] is None,
        row["ranking_value_eV_per_atom"] or 0,
    ))


def chemical_system_structures(elements, limit, directory):
    from pymatgen.core import Composition

    provider = PROVIDERS["mp"]
    entries, pages, coverage = provider.competing_structures(elements, limit)
    records, warnings = [], []
    for index, entry in enumerate(entries, 1):
        record = {"source": "mp", "source_id": entry["material_id"]}
        try:
            formula = Composition(entry["formula_pretty"], strict=True).reduced_composition
            if not formula or not set(formula.get_el_amt_dict()) <= set(elements):
                raise ValueError("Structure formula must belong to the requested chemical system")
            record["formula"] = formula.reduced_formula
            file = directory / "structures" / f"mp-{index:03d}.cif"
            export_cif("mp", provider, entry, formula, file)
            record["cif"] = file.relative_to(directory).as_posix()
        except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
            warnings.append({"source_id": record["source_id"], "message": str(error)})
        records.append(record)
    data = {"status": "completed" if coverage == "complete" and not warnings else "partial",
            "source": "mp", "elements": elements, "coverage": coverage, "pages": pages,
            "formulas": sorted({record["formula"] for record in records if "formula" in record}),
            "records": records, "warnings": warnings}
    path = write_json(directory / "materials.json", data)
    return {"status": data["status"], "coverage": coverage, "data": str(path), "record_count": len(records)}


def command(*, recommend=False):
    parser = output_parser("Rank material records within each source" if recommend else "Query real material databases")
    input_kind = parser.add_mutually_exclusive_group(required=True)
    input_kind.add_argument("--formula")
    if not recommend:
        input_kind.add_argument("--chemical-system", nargs="+")
        parser.add_argument("--include-structures", action="store_true", help="Export CIFs for a Materials Project chemical system")
    parser.add_argument("--sources", choices=PROVIDERS, nargs="+", default=["cod", "oqmd", "aflow"])
    parser.add_argument("--limit", type=int, default=3, help="Records per source")
    args = parser.parse_args()
    phase_structures = not recommend and args.chemical_system and args.include_structures
    limit = require_range(args.limit, 1, 500 if phase_structures else 100, "limit")
    from pymatgen.core import Composition
    if not recommend and args.chemical_system:
        from pymatgen.core import Element
        if args.sources != ["mp"] or len(set(args.chemical_system)) > 8:
            raise ValueError("Competing phase discovery requires Materials Project and at most eight elements")
        elements = sorted({Element(symbol).symbol for symbol in args.chemical_system})
        if args.include_structures:
            return chemical_system_structures(elements, limit, args.out_dir.resolve())
        formulas, complete = PROVIDERS["mp"].competing_formulas(elements, limit)
        data = {"status": "completed" if complete else "partial", "source": "mp",
                "elements": elements, "formulas": formulas, "coverage": "complete" if complete else "truncated"}
        data["data"] = str(write_json(args.out_dir / "materials.json", data).resolve())
        return data
    if not recommend and args.include_structures:
        parser.error("--include-structures requires --chemical-system")

    formula = Composition(args.formula, strict=True)
    if not formula or any(value <= 0 for value in formula.values()):
        raise ValueError("Provide a valid chemical composition")
    result = args.out_dir.resolve()
    records, failures, warnings, coverage = collect(formula, args.sources, limit, result / "structures")
    if recommend:
        records = rank_within_sources(records)
    status = ("failed" if len(failures) == len(set(args.sources)) else
              "partial" if any(row["status"] != "complete" for row in coverage.values()) else
              "completed" if records else "no_results")
    data = {"status": status, "formula": formula.reduced_formula, "records": records,
            "failures": failures, "warnings": warnings, "coverage": coverage}
    name = "recommendations.json" if recommend else "materials.json"
    output = write_json(result / name, data)
    return {"status": status, "record_count": len(records), "data": str(output),
            "structures": sum("cif" in row for row in records),
            "failures": failures, "warnings": warnings}
