"""Request documented HTTP endpoints with bounded response sizes."""
import json
import math
import shutil
import ssl
import subprocess
import tempfile
import urllib.error
import urllib.request
from urllib.parse import urlsplit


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
        "--max-time", str(max(1, math.ceil(timeout))), "--output", "-",
        "--request", "POST" if data is not None else "GET",
    ]
    for name, value in request_headers.items():
        command.extend(("--header", f"{name}: {value}"))
    if data is not None:
        command.extend(("--data-binary", "-"))
    command.append(url)
    error_output = tempfile.TemporaryFile()
    try:
        process = subprocess.Popen(
            command,
            stdin=subprocess.PIPE if data is not None else subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=error_output,
        )
    except OSError as exc:
        error_output.close()
        raise RuntimeError(f"Unable to start curl: {exc.strerror or exc}") from None
    try:
        if data is not None:
            try:
                process.stdin.write(data)
                process.stdin.close()
            except BrokenPipeError:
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


def request(url, payload=None, headers=None, *, raw=False, timeout=60, max_bytes=30_000_000):
    address = urlsplit(url)
    if address.scheme not in {"https", "http"} or not address.hostname or address.username or address.password:
        raise ValueError("Use an HTTP(S) URL without embedded credentials")
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    request_headers = {"User-Agent": "ResearchMind-Agent-Skills/1.0"}
    if data is not None:
        request_headers["Content-Type"] = "application/json"
    request_headers.update(headers or {})
    req = urllib.request.Request(url, data=data, headers=request_headers)
    body = None
    network_errors = []
    try:
        with urllib.request.urlopen(req, timeout=timeout) as response:
            body = response.read(max_bytes + 1)
    except urllib.error.HTTPError as exc:
        raise RuntimeError(f"{address.hostname} returned HTTP {exc.code}") from None
    except (urllib.error.URLError, TimeoutError, OSError) as exc:
        network_errors.append(str(exc))
        if address.scheme == "https" and _looks_like_tls_error(exc):
            try:
                with urllib.request.urlopen(req, timeout=timeout, context=_tls12_context()) as response:
                    body = response.read(max_bytes + 1)
            except urllib.error.HTTPError as retry_error:
                raise RuntimeError(f"{address.hostname} returned HTTP {retry_error.code}") from None
            except (urllib.error.URLError, TimeoutError, OSError) as retry_error:
                network_errors.append(str(retry_error))
        if body is None and address.scheme == "https":
            try:
                body = _read_curl(url, data, request_headers, timeout, max_bytes)
            except (RuntimeError, ValueError) as curl_error:
                network_errors.append(str(curl_error))
    if body is None:
        detail = next((error for error in reversed(network_errors) if error), "unknown network error")
        raise RuntimeError(f"Request to {address.hostname} failed: {detail}") from None
    if len(body) > max_bytes:
        raise ValueError(f"Response from {address.hostname} exceeds {max_bytes} bytes")
    return body if raw else json.loads(body)
