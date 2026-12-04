"""Read public three-dimensional structures from fixed OPTIMADE endpoints."""
from fractions import Fraction
from math import gcd, lcm
import re
from urllib.parse import parse_qs, quote, urlencode, urljoin, urlsplit

from http_client import query_request

FIELDS = ("chemical_formula_reduced,lattice_vectors,cartesian_site_positions,"
          "species_at_sites,species,dimension_types,structure_features")


def alphabetic_formula(composition):
    amounts = [(element, Fraction(str(count)).limit_denominator())
               for element, count in sorted(composition.get_el_amt_dict().items())]
    denominator = lcm(*(count.denominator for _, count in amounts))
    counts = [int(count * denominator) for _, count in amounts]
    divisor = gcd(*counts)
    return "".join(element + (str(count // divisor) if count != divisor else "")
                   for (element, _), count in zip(amounts, counts))


class Optimade:
    def __init__(self, endpoint, *, record_by_filter=False):
        self.endpoint = endpoint
        self.record_by_filter = record_by_filter

    def record_url(self, record):
        identifier = record["id"]
        if self.record_by_filter:
            if not re.fullmatch(r"[A-Za-z0-9_-]+", identifier):
                raise ValueError("Invalid OPTIMADE structure identifier")
            return self.endpoint + "?" + urlencode({"filter": f'id="{identifier}"'})
        if identifier in {"", ".", ".."}:
            raise ValueError("Invalid OPTIMADE structure identifier")
        return self.endpoint.rstrip("/") + "/" + quote(identifier, safe="")

    def query_with_coverage(self, formula, limit):
        expression = f'chemical_formula_reduced="{alphabetic_formula(formula)}" AND nperiodic_dimensions=3'
        url = self.endpoint + "?" + urlencode({"filter": expression, "page_limit": min(limit, 20),
                                                 "response_fields": FIELDS})
        endpoint = urlsplit(self.endpoint)
        entries, seen, visited = [], set(), set()
        for _ in range(6):
            try:
                address = urlsplit(url)
                if (address.scheme != "https" or address.netloc != endpoint.netloc or
                        address.path.rstrip("/") != endpoint.path.rstrip("/") or
                        parse_qs(address.query).get("filter") != [expression] or url in visited):
                    raise ValueError("Invalid OPTIMADE pagination link")
                visited.add(url)
                response = query_request(url, headers={"Accept": "application/vnd.api+json, application/json"})
                rows = response["data"]
                if not isinstance(rows, list):
                    raise ValueError("OPTIMADE did not return a list of structures")
                for row in rows:
                    identifier = row["id"]
                    if not isinstance(identifier, str) or not identifier or identifier in seen:
                        raise ValueError("OPTIMADE returned an invalid or repeated structure identifier")
                    seen.add(identifier)
                    if row["attributes"]["dimension_types"] == [1, 1, 1]:
                        entries.append(row)
                    if len(entries) >= limit:
                        return entries, False, None
                next_page = (response.get("links") or {}).get("next")
                if isinstance(next_page, dict):
                    next_page = next_page.get("href")
                meta = response["meta"]
                more = meta["more_data_available"]
                # JARVIS reports more_data_available for the entire result set even on its last page.
                jarvis_exhausted = self.record_by_filter and meta.get("data_returned") == len(seen)
                if not next_page and (more is False or jarvis_exhausted):
                    return entries, True, None
                if more is not True or not isinstance(next_page, str) or not next_page or not rows:
                    raise ValueError("OPTIMADE returned incomplete pagination metadata")
                url = urljoin(url, next_page)
            except (OSError, ValueError, RuntimeError, TypeError, KeyError) as error:
                if not entries:
                    raise
                return entries, False, error
        return entries, False, None

    def query(self, formula, limit):
        return self.query_with_coverage(formula, limit)[0]

    @staticmethod
    def structure(record):
        from pymatgen.core import Structure

        attributes = record["attributes"]
        if "assemblies" in attributes.get("structure_features", []) or "site_attachments" in attributes.get("structure_features", []):
            raise ValueError("OPTIMADE contains assemblies or attached atoms that require review")
        species = {
            row["name"]: {symbol: fraction for symbol, fraction in zip(row["chemical_symbols"], row["concentration"], strict=True)
                          if symbol != "vacancy" and fraction > 0}
            for row in attributes["species"]
        }
        sites = [species[name] for name in attributes["species_at_sites"]]
        coordinates = attributes["cartesian_site_positions"]
        if len(sites) != len(coordinates) or not sites or not all(sites):
            raise ValueError("OPTIMADE structure includes missing site data")
        return Structure(attributes["lattice_vectors"], sites, coordinates, coords_are_cartesian=True)


mc3d = Optimade("https://optimade.materialscloud.org/main/mc3d-pbesol-v2/v1/structures")
jarvis = Optimade("https://jarvis.nist.gov/optimade/jarvisdft/v1/structures/", record_by_filter=True)
