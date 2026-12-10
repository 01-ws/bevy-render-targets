#!/usr/bin/env python3
"""Drive a running Bistro demo through its dev API (docs/dev-api.md).

Start the demo once with the API switched on:

    BISTRO_DEV_API=1 cargo run -p bistro_demo --release --features dev-api

then, from another shell (Python 3 standard library only):

    python3 scripts/dev-api.py state
    python3 scripts/dev-api.py set upscaler=dlss quality=balanced
    python3 scripts/dev-api.py settle
    python3 scripts/dev-api.py screenshot out.png
    python3 scripts/dev-api.py measure 300
    python3 scripts/dev-api.py sweep --upscalers off,fsr31 --ao cortao,hbao --cameras 0,2 --out runs/a
    python3 scripts/dev-api.py quit

Each command prints the demo's answer as JSON. Exit code 0 on success, 1 when
the demo refuses the request (the error is printed on stderr), 2 when it
cannot be reached.
"""

import argparse
import itertools
import json
import os
import sys
import time
import urllib.error
import urllib.request

DEFAULT_PORT = 15702


class ApiError(Exception):
    """The demo answered with a JSON-RPC error."""

    def __init__(self, code, message):
        super().__init__(f"{message} (code {code})")
        self.code = code
        self.message = message


class Unreachable(Exception):
    """Nothing answers on the port."""


def default_port():
    """The port BISTRO_DEV_API names, as the demo reads it."""
    value = os.environ.get("BISTRO_DEV_API", "").strip().lower()
    if value.isdigit() and int(value) >= 1024:
        return int(value)
    return DEFAULT_PORT


class Client:
    def __init__(self, port, timeout, connect_wait):
        self.url = f"http://127.0.0.1:{port}/"
        self.timeout = timeout
        self.connect_wait = connect_wait
        self.next_id = 1

    def call(self, method, params=None):
        """Calls `method` and returns its result; raises ApiError."""
        request = {"jsonrpc": "2.0", "id": self.next_id, "method": method}
        if params is not None:
            request["params"] = params
        self.next_id += 1
        body = json.dumps(request).encode("utf-8")
        # The demo serves its API from the first frame; it may still be starting.
        deadline = time.monotonic() + self.connect_wait
        while True:
            try:
                http = urllib.request.Request(
                    self.url, data=body, headers={"Content-Type": "application/json"}
                )
                with urllib.request.urlopen(http, timeout=self.timeout) as response:
                    answer = json.loads(response.read().decode("utf-8"))
                break
            except urllib.error.URLError as error:
                refused = isinstance(error.reason, ConnectionRefusedError)
                if refused and time.monotonic() < deadline:
                    time.sleep(0.5)
                    continue
                raise Unreachable(f"{self.url}: {error.reason}") from error
            except ConnectionRefusedError as error:
                if time.monotonic() < deadline:
                    time.sleep(0.5)
                    continue
                raise Unreachable(f"{self.url}: {error}") from error
            except TimeoutError as error:
                raise Unreachable(f"{self.url}: no answer within {self.timeout} s") from error
        if answer.get("error") is not None:
            error = answer["error"]
            raise ApiError(error.get("code"), error.get("message", ""))
        return answer.get("result")


def value_of(text):
    """`key=value`'s value as JSON: true/false, a number, or the text."""
    if text in ("true", "false"):
        return text == "true"
    for kind in (int, float):
        try:
            return kind(text)
        except ValueError:
            pass
    return text


def pairs(items):
    """`key=value` arguments as a dict."""
    params = {}
    for item in items:
        key, sep, value = item.partition("=")
        if not sep or not key:
            raise SystemExit(f"error: `{item}` is not key=value")
        params[key.strip()] = value_of(value.strip())
    return params


def show(result):
    print(json.dumps(result, indent=2))


def split(text):
    return [part.strip() for part in text.split(",") if part.strip()] if text else []


def sweep(client, args):
    """Every combination of the lists: set, settle, screenshot and measure
    each, one JSON line per combination in <out>/sweep.jsonl, its screenshot
    beside it. The first list changes slowest, as in a plan's matrix."""
    axes = [
        ("camera", [value_of(v) for v in split(args.cameras)], "cam{}"),
        ("ao", split(args.ao), "ao-{}"),
        ("upscaler", split(args.upscalers), "{}"),
        ("quality", split(args.qualities), "{}"),
    ]
    axes = [axis for axis in axes if axis[1]]
    if not axes:
        raise SystemExit("error: sweep needs at least one of --cameras, --ao, --upscalers, --qualities")
    out = os.path.abspath(args.out)
    os.makedirs(out, exist_ok=True)
    lines_path = os.path.join(out, "sweep.jsonl")
    fixed = pairs(args.set or [])
    if str(fixed.get("lighting", "")).lower() == "solari":
        raise SystemExit("error: sweep does not run Solari; it is manual only")
    # No menu bar or overlay in the screenshots, as a plan does.
    client.call("bistro.set", {"menu_bar": "off", "performance_overlay": "off", **fixed})
    varying = [len(values) > 1 for _, values, _ in axes]
    settle = pairs(args.settle or [])
    started = time.time()
    combinations = list(itertools.product(*[values for _, values, _ in axes]))
    with open(lines_path, "w", encoding="utf-8") as lines:
        for index, combination in enumerate(combinations, 1):
            wanted = {key: value for (key, _, _), value in zip(axes, combination)}
            labels = [
                label.format(value)
                for (_, _, label), value, varies in zip(axes, combination, varying)
                if varies or not any(varying)
            ]
            name = "-".join(str(label) for label in labels)
            print(f"[{index}/{len(combinations)}] {name}", file=sys.stderr)
            line = {"step": name, "capture_index": index, "requested": {**fixed, **wanted}}
            try:
                applied = client.call("bistro.set", wanted)
                line["unavailable"] = applied.get("unavailable", [])
                if not applied.get("applied"):
                    line["refused"] = applied.get("refused")
                    lines.write(json.dumps(line) + "\n")
                    lines.flush()
                    continue
                settled = client.call("bistro.settle", settle or None)
                shot = client.call(
                    "bistro.screenshot", {"path": os.path.join(out, f"{name}.png")}
                )
                measured = client.call("bistro.measure", {"frames": args.frames})
            except ApiError as error:
                line["error"] = error.message
                lines.write(json.dumps(line) + "\n")
                lines.flush()
                print(f"  {error.message}", file=sys.stderr)
                continue
            measured.update(line)
            measured["settled"] = settled.get("settled")
            measured["converged"] = settled.get("converged")
            measured["screenshot"] = shot.get("path")
            measured["luma_mean"] = shot.get("luma_mean")
            measured["blank_frame"] = shot.get("blank_frame")
            measured["run_started_unix_ms"] = int(started * 1000)
            lines.write(json.dumps(measured) + "\n")
            lines.flush()
            print(
                f"  {measured.get('fps')} fps, p99 {measured.get('p99_ms')} ms, "
                f"upscaler {measured.get('upscaler_running')}, AO {measured.get('ao_running', measured.get('ao_unavailable'))}",
                file=sys.stderr,
            )
    print(json.dumps({"lines": lines_path, "captures": len(combinations)}))


def main():
    parser = argparse.ArgumentParser(
        description="Drive a running Bistro demo through its dev API (docs/dev-api.md)."
    )
    parser.add_argument("--port", type=int, default=default_port(), help="default: BISTRO_DEV_API's port, else 15702")
    parser.add_argument("--timeout", type=float, default=900, help="seconds to wait for an answer (default 900)")
    parser.add_argument("--connect-wait", type=float, default=60, help="seconds to wait for the demo to start listening (default 60)")
    commands = parser.add_subparsers(dest="command", required=True)

    command = commands.add_parser("set", help="change settings: key=value ...")
    command.add_argument("pairs", nargs="+", metavar="key=value")
    command = commands.add_parser("state", help="what runs, and the frame times")
    command.add_argument("--frames", type=int, help="frames the statistics are over (default 120)")
    command = commands.add_parser("settle", help="wait until the picture is settled: [key=value ...]")
    command.add_argument("pairs", nargs="*", metavar="key=value")
    command = commands.add_parser("screenshot", help="save a PNG")
    command.add_argument("path")
    command = commands.add_parser("measure", help="measure frames")
    command.add_argument("frames", type=int, nargs="?", default=240)
    commands.add_parser("quit", help="quit the demo")
    command = commands.add_parser("sweep", help="set, settle, screenshot and measure every combination")
    command.add_argument("--cameras", help="e.g. 0,2,5")
    command.add_argument("--ao", help="e.g. cortao,hbao,off")
    command.add_argument("--upscalers", help="e.g. off,fsr31,dlss")
    command.add_argument("--qualities", help="e.g. quality,balanced,performance")
    command.add_argument("--set", nargs="*", metavar="key=value", help="set once before the sweep")
    command.add_argument("--settle", nargs="*", metavar="key=value", help="each settle's params")
    command.add_argument("--frames", type=int, default=240, help="frames measured each (default 240)")
    command.add_argument("--out", required=True, help="folder for sweep.jsonl and the screenshots")
    args = parser.parse_args()

    client = Client(args.port, args.timeout, args.connect_wait)
    try:
        if args.command == "set":
            show(client.call("bistro.set", pairs(args.pairs)))
        elif args.command == "state":
            show(client.call("bistro.state", {"frames": args.frames} if args.frames else None))
        elif args.command == "settle":
            show(client.call("bistro.settle", pairs(args.pairs) or None))
        elif args.command == "screenshot":
            show(client.call("bistro.screenshot", {"path": os.path.abspath(args.path)}))
        elif args.command == "measure":
            show(client.call("bistro.measure", {"frames": args.frames}))
        elif args.command == "quit":
            show(client.call("bistro.quit"))
        elif args.command == "sweep":
            sweep(client, args)
    except ApiError as error:
        print(f"error: {error.message}", file=sys.stderr)
        return 1
    except Unreachable as error:
        print(f"error: the demo does not answer at {error} (started with BISTRO_DEV_API and --features dev-api?)", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
