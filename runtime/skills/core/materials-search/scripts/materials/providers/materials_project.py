import os
from itertools import combinations
from time import monotonic
from urllib.parse import urlencode

from http_client import query_request, request

FIELDS = "material_id,formula_pretty,band_gap,density,energy_above_hull,structure,theoretical,database_IDs"
SUMMARY_URL = "https://api.materialsproject.org/materials/summary/?"


def chemical_subsystems(elements):
    elements = sorted(set(elements))
    return ["-".join(group) for size in range(1, len(elements) + 1) for group in combinations(elements, size)]


def competing_formulas(elements, limit):
    key = os.getenv("MP_API_KEY")
    if not key:
        raise RuntimeError("Set MP_API_KEY to search Materials Project competing phases")
    params = urlencode({"chemsys": ",".join(chemical_subsystems(elements)), "_limit": limit + 1,
                        "_fields": "material_id,formula_pretty"})
    result = request(SUMMARY_URL + params, headers={"X-API-KEY": key})
    entries = result["data"]
    total = result.get("meta", {}).get("total_doc", len(entries))
    complete = len(entries) <= limit and total <= len(entries)
    return list(dict.fromkeys(entry["formula_pretty"] for entry in entries[:limit])), complete


def competing_structures(elements, limit):
    key = os.getenv("MP_API_KEY")
    if not key:
        raise RuntimeError("Set MP_API_KEY to search Materials Project competing phases")
    systems = ",".join(chemical_subsystems(elements))
    entries, seen, pages = [], set(), []
    deadline = float(os.getenv("SCIMESH_QUERY_DEADLINE", "inf"))
    while len(entries) < limit:
        offset = len(entries)
        size = min(25, limit - offset)
        params = urlencode({"chemsys": systems, "deprecated": "false", "_skip": offset, "_limit": size,
                            "_sort_fields": "material_id", "_fields": "material_id,formula_pretty,structure"})
        try:
            # Leave time for local CIF export and result receipts before the host deadline.
            timeout = min(60, deadline - monotonic() - 5)
            if timeout <= 0:
                raise TimeoutError("Query deadline exceeded")
            response = request(SUMMARY_URL + params, headers={"X-API-KEY": key}, timeout=timeout)
            records = response["data"]
            identifiers = {row["material_id"] for row in records}
            if len(records) > size or len(identifiers) != len(records) or seen.intersection(identifiers):
                raise ValueError("Materials Project returned an inconsistent page")
            if any(not isinstance(ident, str) or not ident for ident in identifiers):
                raise ValueError("Materials Project returned an invalid material ID")
            total = response.get("meta", {}).get("total_doc")
            if total is not None and (type(total) is not int or total < offset + len(records)):
                raise ValueError("Materials Project returned an inconsistent result count")
            if not records and total is not None and total > offset:
                raise ValueError("Materials Project returned an empty page before the end of the query")
        except (OSError, ValueError, RuntimeError, KeyError, TypeError, AttributeError) as error:
            pages.append({"offset": offset, "status": "failed", "reason": str(error)})
            return entries, pages, "request_failed"
        entries.extend(records)
        seen.update(identifiers)
        exhausted = len(entries) == total if total is not None else len(records) < size
        last_page = "complete" if exhausted else "truncated" if len(entries) == limit else "more"
        pages.append({"offset": offset, "count": len(records), "total": total, "status": last_page})
        if exhausted:
            return entries, pages, "complete"
    return entries, pages, "truncated"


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
    return query_with_coverage(formula, limit)[0]


def query_with_coverage(formula, limit):
    key = os.getenv("MP_API_KEY")
    if not key:
        raise RuntimeError("Set MP_API_KEY to query Materials Project")
    params = urlencode({"formula": formula.reduced_formula, "_limit": limit, "_fields": FIELDS})
    response = query_request(
        "https://api.materialsproject.org/materials/summary/?" + params,
        headers={"X-API-KEY": key},
    )
    rows = response["data"]
    total = response.get("meta", {}).get("total_doc", len(rows))
    return rows, len(rows) == total, None


def structure(record):
    from pymatgen.core import Structure

    return Structure.from_dict(record["structure"])
