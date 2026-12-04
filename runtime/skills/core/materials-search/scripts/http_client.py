"""Request documented HTTP endpoints with bounded response sizes."""
import json
import os
import shutil
import ssl
import subprocess
import tempfile
from time import monotonic, sleep
import urllib.error
import urllib.request
from urllib.parse import urlsplit


class RemoteHttpError(RuntimeError):
    def __init__(self, host, error):
        super().__init__(f"{host} returned HTTP {error.code}")
        self.status = error.code
        self.retry_after = error.headers.get("Retry-After") if error.headers else None


class RemoteNetworkError(RuntimeError):
    pass


def query_request(url, **options):
    """Bound each request and reserve time for exporting structures and receipts."""
    deadline = float(os.getenv("SCIMESH_QUERY_DEADLINE", "inf")) - 5
    for attempt in range(2):
        try:
            return request(url, timeout=8, deadline=deadline, **options)
        except (RemoteHttpError, RemoteNetworkError, TimeoutError) as error:
            delay = 0.25
            if isinstance(error, RemoteHttpError):
                if error.status != 429 and not 500 <= error.status < 600:
                    raise
                if error.retry_after:
                    if not error.retry_after.isascii() or not error.retry_after.isdecimal():
                        raise
                    delay = max(delay, int(error.retry_after))
            if attempt or deadline - monotonic() <= delay + 1:
                raise
            sleep(delay)


def _tls12_context():
    """Keep certificate verification, but retry servers that reject TLS 1.3."""
    context = ssl.create_default_context()
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.maximum_version = ssl.TLSVersion.TLSv1_2
    return context


def _looks_like_tls_error(exc):
    current = exc
    parts = []
    while current is not None:
        parts.append(str(current))
        current = getattr(current, "reason", None)
    text = " ".join(parts).lower()
    return isinstance(exc, ssl.SSLError) or any(token in text for token in (
        "ssl", "tls", "handshake", "wrong version number", "protocol version",
        "eof occurred", "certificate verify failed",
    ))


def _read_curl(url, data, request_headers, timeout, max_bytes):
    """Use the system curl TLS stack when Python/OpenSSL cannot negotiate."""
    curl = shutil.which("curl")
    if not curl:
        raise RuntimeError("curl is not installed")
    command = [
        curl, "--silent", "--show-error", "--fail",
        "--max-time", f"{max(0.001, timeout):.3f}", "--output", "-",
        "--request", "POST" if data is not None else "GET",
    ]
    header_lines = [f"{name}: {value}" for name, value in request_headers.items()]
    if any("\r" in header or "\n" in header for header in header_lines):
        raise ValueError("Invalid HTTP header")
    if data is None:
        command.extend(("--header", "@-"))
        input_data = ("\n".join(header_lines) + "\n").encode("utf-8")
    else:
        for header in header_lines:
            command.extend(("--header", header))
        input_data = data
    if data is not None:
        command.extend(("--data-binary", "-"))
    command.append(url)
    output_dir = os.getenv("SCIMESH_OUTPUT_DIR")
    error_output = tempfile.TemporaryFile(dir=output_dir if output_dir and os.path.isdir(output_dir) else os.getcwd())
    try:
        process = subprocess.Popen(
            command,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=error_output,
        )
    except OSError as exc:
        error_output.close()
        raise RuntimeError(f"Unable to start curl: {exc.strerror or exc}") from None
    try:
        try:
            process.stdin.write(input_data)
        except BrokenPipeError:
            pass
        finally:
            process.stdin.close()
        body = process.stdout.read(max_bytes + 1)
        if len(body) > max_bytes:
            process.kill()
            process.wait()
            raise ValueError(f"Response from {urlsplit(url).hostname} exceeds {max_bytes} bytes")
        try:
            return_code = process.wait(timeout=max(1, timeout))
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
            raise RuntimeError("curl request timed out") from None
        if return_code:
            error_output.seek(0)
            detail = error_output.read(2048).decode("utf-8", "replace").strip().replace("\n", " ")
            detail = detail[:300] or f"exit code {return_code}"
            raise RuntimeError(f"curl request failed: {detail}")
        return body
    finally:
        process.stdout.close()
        error_output.close()


def request(url, payload=None, headers=None, *, raw=False, timeout=60, max_bytes=30_000_000, deadline=None):
    address = urlsplit(url)
    if address.scheme not in {"https", "http"} or not address.hostname or address.username or address.password:
        raise ValueError("Use an HTTP(S) URL without embedded credentials")
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    request_headers = {"User-Agent": "ResearchMind-Agent-Skills/1.0"}
    if data is not None:
        request_headers["Content-Type"] = "application/json"
    request_headers.update(headers or {})
    req = urllib.request.Request(url, data=data, headers=request_headers)
    deadline = min(deadline if deadline is not None else float("inf"),
                   float(os.getenv("SCIMESH_QUERY_DEADLINE", "inf")))
    attempt_deadline = None

    def remaining():
        nonlocal attempt_deadline
        now = monotonic()
        if attempt_deadline is None:
            attempt_deadline = min(deadline, now + timeout)
        available = attempt_deadline - now
        if available <= 0:
            raise TimeoutError("Query deadline exceeded")
        return available

    body = None
    network_errors = []
    try:
        with urllib.request.urlopen(req, timeout=remaining()) as response:
            body = response.read(max_bytes + 1)
    except urllib.error.HTTPError as exc:
        raise RemoteHttpError(address.hostname, exc) from None
    except (urllib.error.URLError, TimeoutError, OSError) as exc:
        network_errors.append(str(exc))
        if address.scheme == "https" and _looks_like_tls_error(exc):
            try:
                with urllib.request.urlopen(req, timeout=remaining(), context=_tls12_context()) as response:
                    body = response.read(max_bytes + 1)
            except urllib.error.HTTPError as retry_error:
                raise RemoteHttpError(address.hostname, retry_error) from None
            except (urllib.error.URLError, TimeoutError, OSError) as retry_error:
                network_errors.append(str(retry_error))
        if body is None and address.scheme == "https":
            try:
                body = _read_curl(url, data, request_headers, remaining(), max_bytes)
            except (RuntimeError, ValueError) as curl_error:
                network_errors.append(str(curl_error))
    if body is None:
        detail = next((error for error in reversed(network_errors) if error), "unknown network error")
        raise RemoteNetworkError(f"Request to {address.hostname} failed: {detail}") from None
    if len(body) > max_bytes:
        raise ValueError(f"Response from {address.hostname} exceeds {max_bytes} bytes")
    return body if raw else json.loads(body)
