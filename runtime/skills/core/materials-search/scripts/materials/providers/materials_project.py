import os
from itertools import combinations
from urllib.parse import urlencode

from http_client import request

FIELDS = "material_id,formula_pretty,band_gap,density,energy_above_hull,structure,theoretical,database_IDs"


def competing_formulas(elements, limit):
    key = os.getenv("MP_API_KEY")
    if not key:
        raise RuntimeError("Set MP_API_KEY to search Materials Project competing phases")
    elements = sorted(set(elements))
    systems = ["-".join(group) for size in range(1, len(elements) + 1) for group in combinations(elements, size)]
    params = urlencode({"chemsys": ",".join(systems), "_limit": limit + 1,
                        "_fields": "material_id,formula_pretty"})
    result = request("https://api.materialsproject.org/materials/summary/?" + params, headers={"X-API-KEY": key})
    entries = result["data"]
    total = result.get("meta", {}).get("total_doc", len(entries))
    complete = len(entries) <= limit and total <= len(entries)
    return list(dict.fromkeys(entry["formula_pretty"] for entry in entries[:limit])), complete


def query_elements(elements, excluded, limit):
    key = os.getenv("MP_API_KEY")
    if not key:
        raise RuntimeError("Materials Project is not configured; retrieve cited formulas from literature and query the public sources")
    params = {"elements": ",".join(elements), "_limit": limit, "_fields": FIELDS}
    if excluded:
        params["exclude_elements"] = ",".join(excluded)
    return request("https://api.materialsproject.org/materials/summary/?" + urlencode(params),
                   headers={"X-API-KEY": key})["data"]


def query(formula, limit):
    key = os.getenv("MP_API_KEY")
    if not key:
        raise RuntimeError("Set MP_API_KEY to query Materials Project")
    params = urlencode({"formula": formula.reduced_formula, "_limit": limit, "_fields": FIELDS})
    return request(
        "https://api.materialsproject.org/materials/summary/?" + params,
        headers={"X-API-KEY": key},
    )["data"]


def structure(record):
    from pymatgen.core import Structure

    return Structure.from_dict(record["structure"])
