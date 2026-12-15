#!/usr/bin/env python3
"""Drive a running demo through its dev API (docs/dev-api.md).

Start the demo once with the API switched on:

    BRT_DEV_API=1 cargo run -p demo --release --features dev-api

then, from another shell (Python 3 standard library only):

    python3 scripts/dev-api.py state
    python3 scripts/dev-api.py set upscaler=dlss quality=balanced
    python3 scripts/dev-api.py settle
    python3 scripts/dev-api.py screenshot out.png
    python3 scripts/dev-api.py measure 300
    python3 scripts/dev-api.py scenes
    python3 scripts/dev-api.py scene proving-ground
    python3 scripts/dev-api.py camera Carts
    python3 scripts/dev-api.py camera --position 10,2,5 --look-at 0,1,0 --fov 50
    python3 scripts/dev-api.py sun 30 45
    python3 scripts/dev-api.py sun --time 17.8 --orbit 90
    python3 scripts/dev-api.py water '{"foam": 0.25, "reflection": 0.6}'
    python3 scripts/dev-api.py water '{"liquid": "lava", "temperature": 1500}'
    python3 scripts/dev-api.py shot out/carts.png --camera Carts --clean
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
    """The port BRT_DEV_API names, as the demo reads it."""
    value = os.environ.get("BRT_DEV_API", "").strip().lower()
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
    client.call("demo.set", {"menu_bar": "off", "performance_overlay": "off", **fixed})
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
                applied = client.call("demo.set", wanted)
                line["unavailable"] = applied.get("unavailable", [])
                if not applied.get("applied"):
                    line["refused"] = applied.get("refused")
                    lines.write(json.dumps(line) + "\n")
                    lines.flush()
                    continue
                settled = client.call("demo.settle", settle or None)
                shot = client.call(
                    "demo.screenshot", {"path": os.path.join(out, f"{name}.png")}
                )
                measured = client.call("demo.measure", {"frames": args.frames})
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


def add_pose(command):
    """The arguments a view's pose is given with."""
    command.add_argument("--position", help="x,y,z")
    command.add_argument("--look-at", help="x,y,z")
    command.add_argument("--yaw", type=float, help="degrees; 0 looks along -Z, 90 along +X")
    command.add_argument("--pitch", type=float, help="degrees up from the horizon")
    command.add_argument("--fov", type=float, help="vertical field of view, degrees")


def joined(argv):
    """`--position -2,2,14` as `--position=-2,2,14`: a coordinate that starts
    with a minus is not a flag, which is what argparse takes it for."""
    out = []
    for word in argv:
        if out and out[-1] in ("--position", "--look-at") and word[:1] == "-" and word[1:2] != "-":
            out[-1] = f"{out[-1]}={word}"
        else:
            out.append(word)
    return out


def vec3(text, name):
    parts = [part for part in text.replace(" ", "").split(",") if part]
    if len(parts) != 3:
        raise SystemExit(f"{name}: three numbers, x,y,z")
    return [float(part) for part in parts]


def pose(args):
    """`demo.camera`'s params from the command line; None reads the pose."""
    params = {}
    if args.preset is not None:
        params["camera"] = int(args.preset) if args.preset.isdigit() else args.preset
    if args.position:
        params["position"] = vec3(args.position, "--position")
    if args.look_at:
        params["look_at"] = vec3(args.look_at, "--look-at")
    if args.yaw is not None:
        params["yaw_deg"] = args.yaw
    if args.pitch is not None:
        params["pitch_deg"] = args.pitch
    if args.fov is not None:
        params["fov_degrees"] = args.fov
    return params or None


def shot(client, args):
    """Scene, view, settle, screenshot: what looking at a place takes."""
    answer = {}
    if args.scene:
        answer["scene"] = client.call("demo.scene", {"scene": args.scene})
    where = pose(args)
    if where:
        answer["camera"] = client.call("demo.camera", where)
    before = None
    if args.clean:
        before = client.call("demo.state")["settings"]
        client.call("demo.set", {"menu_bar": "off", "performance_overlay": "off"})
    try:
        settled = client.call("demo.settle")
        answer["converged"] = settled.get("converged")
        answer["screenshot"] = client.call("demo.screenshot", {"path": os.path.abspath(args.path)})
    finally:
        if before is not None:
            client.call(
                "demo.set",
                {key: before[key] for key in ("menu_bar", "performance_overlay") if key in before},
            )
    show(answer)


def main():
    parser = argparse.ArgumentParser(
        description="Drive a running demo through its dev API (docs/dev-api.md)."
    )
    parser.add_argument("--port", type=int, default=default_port(), help="default: BRT_DEV_API's port, else 15702")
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
    command.add_argument("--clip", type=float, metavar="SECONDS",
                         help="of a scene that moves: put its animation here first, so two runs show the same moment")
    command.add_argument("--frames", type=int, help="with --clip: frames to let go by before the picture (default 60)")
    command.add_argument("--step-ms", type=float, help="with --clip: how long each of those frames is (default 16.667)")
    command = commands.add_parser("measure", help="measure frames")
    command.add_argument("frames", type=int, nargs="?", default=240)
    command = commands.add_parser("scene", help="switch scene (a pack id: proving-ground, or any pack installed into packs/; see `scenes`) and wait until it is ready")
    command.add_argument("name")
    command.add_argument("--no-wait", action="store_true", help="answer once the change is made, not when it is ready")
    commands.add_parser("scenes", help="the scenes and their static cameras")
    command = commands.add_parser("layer", help="the shown scene's layers; or switch one: its id and on|off")
    command.add_argument("id", nargs="?")
    command.add_argument("state", nargs="?", choices=["on", "off"])
    command = commands.add_parser("effects", help="the scene's camera effects; or set them: JSON in the form of a manifest's [effects]")
    command.add_argument("json", nargs="?", help="e.g. {\"focus\": {\"distance\": 4}, \"vignette\": 0.3}; {\"vignette\": 0} for none")
    command = commands.add_parser("camera", help="the view's pose; or put it on a static camera (index or name) or at a position")
    command.add_argument("preset", nargs="?", help="a static camera of the shown scene: its index or its name")
    add_pose(command)
    command = commands.add_parser("sun", help="where the sun is; or place it: azimuth and elevation in degrees; "
                                  "or move it along the scene's arc: --time, --orbit, --noon")
    command.add_argument("azimuth", type=float, nargs="?")
    command.add_argument("elevation", type=float, nargs="?")
    command.add_argument("--time", type=float, metavar="HOURS", help="hold the clock at this hour on the scene's arc (0 to 24)")
    command.add_argument("--orbit", type=float, metavar="DEGREES", help="swing the sun round the scene at its hour (0 is the scene's own sun)")
    command.add_argument("--noon", type=float, metavar="DEGREES", help="the sun's height at noon on the arc (1 to 90)")
    command.add_argument("--swap", action="store_true", help="day to the scene's night or back, as N does ([sun.night])")
    command = commands.add_parser("fire", help="the shown scene's fires; or light one: JSON in the words of a manifest's [[fire]], or {\"clear\": true}")
    command.add_argument("json", nargs="?", help='e.g. {"kind": "campfire", "position": [21, 3.4, 24]}')
    command = commands.add_parser("water", help="the shown scene's water; or change it: JSON in the words of a manifest's [[water]] (a \"liquid\" is poured first: water, ocean, emerald, diamond, swamp, poison, lava, tar, oil, blood, mud, acid, molten_metal, glacial, hot_spring, mercury)")
    command.add_argument("json", nargs="?", help="e.g. {\"foam\": 0.25, \"reflection\": 0.6} or {\"liquid\": \"tar\", \"bubbles\": 0.5}")
    command = commands.add_parser("shot", help="place the view, settle and save a PNG, in one go")
    command.add_argument("path")
    command.add_argument("--scene", help="switch to this scene first")
    command.add_argument("--camera", dest="preset", help="a static camera: its index or its name")
    add_pose(command)
    command.add_argument("--clean", action="store_true", help="without the menu bar and the performance overlay (both come back)")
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
    args = parser.parse_args(joined(sys.argv[1:]))

    client = Client(args.port, args.timeout, args.connect_wait)
    try:
        if args.command == "set":
            show(client.call("demo.set", pairs(args.pairs)))
        elif args.command == "state":
            show(client.call("demo.state", {"frames": args.frames} if args.frames else None))
        elif args.command == "settle":
            show(client.call("demo.settle", pairs(args.pairs) or None))
        elif args.command == "screenshot":
            params = {"path": os.path.abspath(args.path)}
            if args.clip is not None:
                params["clip_seconds"] = args.clip
            if args.frames is not None:
                params["frames"] = args.frames
            if args.step_ms is not None:
                params["step_ms"] = args.step_ms
            show(client.call("demo.screenshot", params))
        elif args.command == "measure":
            show(client.call("demo.measure", {"frames": args.frames}))
        elif args.command == "scene":
            show(client.call("demo.scene", {"scene": args.name, "wait": not args.no_wait}))
        elif args.command == "scenes":
            show(client.call("demo.scenes"))
        elif args.command == "layer":
            if (args.id is None) != (args.state is None):
                parser.error("layer: an id and on|off, or neither to list them")
            params = None if args.id is None else {"layer": args.id, "on": args.state == "on"}
            show(client.call("demo.layer", params))
        elif args.command == "effects":
            show(client.call("demo.effects", None if args.json is None else json.loads(args.json)))
        elif args.command == "camera":
            show(client.call("demo.camera", pose(args)))
        elif args.command == "sun":
            if (args.azimuth is None) != (args.elevation is None):
                parser.error("sun: both the azimuth and the elevation, or neither")
            arc = {
                key: value
                for key, value in (("time_hours", args.time), ("orbit_deg", args.orbit), ("noon_elevation_deg", args.noon))
                if value is not None
            }
            if arc and args.azimuth is not None:
                parser.error("sun: an azimuth and an elevation, or --time/--orbit/--noon, not both")
            if args.swap and (arc or args.azimuth is not None):
                parser.error("sun: --swap alone")
            params = {"swap": True} if args.swap else (arc or None)
            if args.azimuth is not None:
                params = {"azimuth_deg": args.azimuth, "elevation_deg": args.elevation}
            show(client.call("demo.sun", params))
        elif args.command == "fire":
            show(client.call("demo.fire", None if args.json is None else json.loads(args.json)))
        elif args.command == "water":
            show(client.call("demo.water", None if args.json is None else json.loads(args.json)))
        elif args.command == "shot":
            shot(client, args)
        elif args.command == "quit":
            show(client.call("demo.quit"))
        elif args.command == "sweep":
            sweep(client, args)
    except ApiError as error:
        print(f"error: {error.message}", file=sys.stderr)
        return 1
    except Unreachable as error:
        print(f"error: the demo does not answer at {error} (started with BRT_DEV_API and --features dev-api?)", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
