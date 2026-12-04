from urllib.parse import urlencode

from http_client import query_request

ROOT = "https://oqmd.org/oqmdapi/formationenergy"


def query(formula, limit):
    return query_with_coverage(formula, limit)[0]


def query_with_coverage(formula, limit):
    url = ROOT + "?" + urlencode({"composition": formula.reduced_formula, "limit": limit})
    response = query_request(url)
    more = response.get("meta", {}).get("more_data_available") or (response.get("links") or {}).get("next")
    return response["data"], not more, None


def structure(record):
    from pymatgen.core import Lattice, Structure

    species = []
    coordinates = []
    for site in record["sites"]:
        symbol, fractions = site.split("@", 1)
        species.append(symbol.strip())
        coordinates.append([float(fraction) for fraction in fractions.split()])
    return Structure(Lattice(record["unit_cell"]), species, coordinates)
