"""Discover existing structures containing every requested element."""
from common import execute, output_parser, require_range, write_json
from materials.discovery import discover, normalize_elements


def run():
    parser = output_parser(__doc__)
    parser.add_argument("--elements", nargs="+", required=True)
    parser.add_argument("--exclude-elements", nargs="+", default=[])
    parser.add_argument("--sources", choices=["mp", "cod", "oqmd", "aflow"], nargs="+", default=["mp"])
    parser.add_argument("--formulas", nargs="+", default=[], help="Cited formulas for exact-source fallback; not generated compositions")
    parser.add_argument("--limit", type=int, default=30, help="Maximum unique structures returned")
    args = parser.parse_args()
    elements, excluded = normalize_elements(args.elements), normalize_elements(args.exclude_elements)
    if set(elements) & set(excluded):
        raise ValueError("A required element is also excluded")
    require_range(args.limit, 1, 100, "limit")
    result = discover(elements, excluded, args.sources, args.formulas, args.limit, args.out_dir)
    write_json(args.out_dir / "materials.json", result)
    return result


if __name__ == "__main__":
    raise SystemExit(execute(run))
