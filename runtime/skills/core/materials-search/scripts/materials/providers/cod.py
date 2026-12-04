from urllib.parse import urlencode

from http_client import query_request

ROOT = "https://www.crystallography.net/cod"


def query(formula, limit):
    text = " ".join(
        symbol + (str(int(count)) if int(count) != 1 else "")
        for symbol, count in sorted(formula.get_el_amt_dict().items())
    )
    url = ROOT + "/result?" + urlencode({"formula": text, "format": "json", "maxv": limit})
    result = query_request(url)
    if not isinstance(result, list):
        raise ValueError("COD returned an unexpected result")
    return result[:limit]


def record_url(record):
    identifier = str(record["file"])
    if not identifier.isascii() or not identifier.isdecimal():
        raise ValueError("Invalid COD identifier")
    return f"{ROOT}/{identifier}.cif"


def cif(record):
    return query_request(record_url(record), raw=True).decode("utf-8-sig")
