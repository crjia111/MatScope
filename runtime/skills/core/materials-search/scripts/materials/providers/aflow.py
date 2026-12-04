import re
from urllib.parse import quote

from http_client import query_request

ROOT = "https://aflow.org/API/aflux/"
FIELDS = "species,composition,auid,enthalpy_formation_atom"


def fetch(query):
    result = query_request(ROOT + "?" + quote(query, safe="(),:"))
    records = list(result.values()) if isinstance(result, dict) else result
    if not isinstance(records, list):
        raise ValueError("AFLOW returned an unexpected result")
    return records


def query(formula, limit):
    return query_with_coverage(formula, limit)[0]


def query_with_coverage(formula, limit):
    from pymatgen.core import Composition

    amounts = formula.get_el_amt_dict()
    species = ",".join(sorted(amounts))
    rows = []
    # AFLOW's compound strings may describe a supercell (Si2, Si8, ...).
    # Query by species and check the reduced stoichiometry independently.
    page_size = min(100, max(limit, 30))
    for page in range(1, 5):
        query = f"species({species}),nspecies({len(amounts)}),{FIELDS},paging({page},{page_size})"
        try:
            records = fetch(query)
        except (OSError, ValueError, RuntimeError) as error:
            if page == 1:
                raise
            return rows, False, error
        for entry in records:
            symbols = entry.get("species", [])
            counts = entry.get("composition", [])
            candidate = Composition(dict(zip(symbols, counts)))
            if candidate.reduced_composition == formula.reduced_composition:
                rows.append(entry)
            if len(rows) == limit:
                return rows, False, None
        if len(records) < page_size:
            return rows, True, None
    return rows, False, None


def record_url(record):
    match = re.fullmatch(r"(?:aflowlib\.duke\.edu|aflow\.org):?(?:/)?(AFLOWDATA/(?:[\w.+-]+/)*([\w.+-]+)/([\w.+-]+))",
                         record.get("aurl", ""), re.ASCII)
    if not match or any(part in {".", ".."} for part in match[1].split("/")):
        raise ValueError("Invalid AFLOW data path")
    path, system, identifier = match.groups()
    return f"https://aflow.org/{path}/{system}.{identifier}.cif"


def load_structures(records):
    for start in range(0, len(records), 20):
        batch = {row["auid"]: row for row in records[start:start + 20]
                 if re.fullmatch(r"aflow:[0-9a-f]+", row["auid"])}
        if not batch:
            continue
        identifiers = ":".join(f"'{identifier}'" for identifier in batch)
        try:
            found = fetch(f"auid({identifiers}),geometry,positions_fractional,paging(1,{len(batch)})")
        except (OSError, ValueError, RuntimeError):
            # The per-record CIF endpoint remains available for missing batch results.
            break
        for row in found:
            identifier = row.get("auid")
            if identifier in batch and row.get("geometry") and row.get("positions_fractional"):
                batch[identifier].update(geometry=row["geometry"], positions_fractional=row["positions_fractional"])


def structure(record):
    from pymatgen.core import Lattice, Structure

    if "geometry" not in record:
        return Structure.from_str(query_request(record_url(record), raw=True).decode("utf-8-sig"), fmt="cif")
    symbols = [
        symbol for symbol, count in zip(record["species"], record["composition"])
        for _ in range(int(count))
    ]
    return Structure(
        Lattice.from_parameters(*record["geometry"][:6]), symbols,
        record["positions_fractional"],
    )
