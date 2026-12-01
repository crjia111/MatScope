"""Request documented HTTP endpoints with bounded response sizes."""
import json
from ipaddress import ip_address
import socket
import urllib.error
import urllib.request
from urllib.parse import urlsplit


def public_https(url):
    address = urlsplit(url)
    if address.scheme != "https" or not address.hostname or address.username or address.password:
        raise ValueError("Scheduled paper downloads require a public HTTPS URL")
    addresses = socket.getaddrinfo(address.hostname, address.port or 443, type=socket.SOCK_STREAM)
    if not addresses or any(not ip_address(record[4][0]).is_global for record in addresses):
        raise ValueError("Paper download host did not resolve to a public address")


class PublicRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        public_https(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def request(url, payload=None, headers=None, *, raw=False, timeout=60, max_bytes=30_000_000, public_only=False):
    address = urlsplit(url)
    if address.scheme not in {"https", "http"} or not address.hostname or address.username or address.password:
        raise ValueError("Use an HTTP(S) URL without embedded credentials")
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    request_headers = {"User-Agent": "ResearchMind-Agent-Skills/1.0"}
    if data is not None:
        request_headers["Content-Type"] = "application/json"
    request_headers.update(headers or {})
    req = urllib.request.Request(url, data=data, headers=request_headers)
    open_url = urllib.request.urlopen
    if public_only:
        public_https(url)
        open_url = urllib.request.build_opener(PublicRedirect()).open
    try:
        with open_url(req, timeout=timeout) as response:
            body = response.read(max_bytes + 1)
    except urllib.error.HTTPError as exc:
        raise RuntimeError(f"{address.hostname} returned HTTP {exc.code}") from None
    except (urllib.error.URLError, TimeoutError, OSError):
        raise RuntimeError(f"Request to {address.hostname} failed") from None
    if len(body) > max_bytes:
        raise ValueError(f"Response from {address.hostname} exceeds {max_bytes} bytes")
    return body if raw else json.loads(body)
