#!/usr/bin/env python3
"""Exercise nested Wayland pacing and shutdown on a private KWin output."""

import argparse
import contextlib
import json
import os
from pathlib import Path
import re
import shlex
import signal
import socket
import subprocess
import tempfile
import time


PORTAL = "org.freedesktop.impl.portal.desktop.coquille-files"
SCRIPTING = ("org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting")


def wait_for(description, probe, seconds=4):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if result := probe():
            return result
        time.sleep(0.025)
    raise RuntimeError(description)


def trial_timeout(_signal, _frame):
    raise TimeoutError("limite externe de 22 secondes atteinte")


def terminate(_signal, _frame):
    raise SystemExit(1)


class Trial:
    def __init__(self, path, args, cleanup):
        self.path = path
        self.args = args
        self.cleanup = cleanup
        self.env = os.environ.copy()
        for key in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "COQUILLE_SOCKET"):
            self.env.pop(key, None)
        for key in ("RUNTIME", "CONFIG", "DATA", "CACHE", "STATE"):
            directory = path / key.lower()
            directory.mkdir(mode=0o700)
            self.env["XDG_RUNTIME_DIR" if key == "RUNTIME" else f"XDG_{key}_HOME"] = str(directory)
        self.env.update(XDG_SESSION_TYPE="wayland", QT_QPA_PLATFORMTHEME="generic",
                        QT_FORCE_STDERR_LOGGING="1", QT_LOGGING_RULES="kwin_scripting.debug=true",
                        ICED_BACKEND="tiny-skia", RUST_LOG="info")
        # A bus without service activation cannot start the user's desktop services.
        bus = path / "bus.conf"
        bus.write_text("""<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>
<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy>
</busconfig>""")
        address = f"unix:path={path}/bus"
        self.start("bus", "dbus-daemon", f"--config-file={bus}", "--nofork", f"--address={address}")
        wait_for("bus privé absent", (path / "bus").exists)
        self.env["DBUS_SESSION_BUS_ADDRESS"] = address
        self.runtime = path / "runtime"
        self.config = path / "config.toml"
        self.config.write_text("[animations]\nenabled = false\n")

    def start(self, name, *command, **env):
        with (self.path / f"{name}.log").open("wb") as log:
            process = subprocess.Popen(
                command, env=self.env | env, start_new_session=True,
                stdout=log, stderr=subprocess.STDOUT,
            )
        self.cleanup.callback(self.stop, process)
        return process

    @staticmethod
    def stop(process):
        # Also stops spawned clients and handles a compositor blocked inside EGL.
        with contextlib.suppress(ProcessLookupError):
            os.killpg(process.pid, signal.SIGKILL)
        process.wait(timeout=2)

    def bus(self, *args, check=True):
        return subprocess.run(
            ["busctl", "--address=" + self.env["DBUS_SESSION_BUS_ADDRESS"], "--timeout=2", *args],
            timeout=3, capture_output=True, text=True, check=check,
        )

    def start_host(self):
        mesa = self.mesa()
        self.start("kwin", "kwin_wayland", "--virtual", "--width", "1848", "--height", "1042",
                   "--socket", "host", "--no-lockscreen", "--no-global-shortcuts", "--no-kactivities",
                   **mesa)
        wait_for("KWin indisponible", lambda: self.bus("status", "org.kde.KWin", check=False).returncode == 0)

    @staticmethod
    def mesa():
        return {"LIBGL_ALWAYS_SOFTWARE": "1",
                "__EGL_VENDOR_LIBRARY_FILENAMES": "/usr/share/glvnd/egl_vendor.d/50_mesa.json"}

    def start_nested(self, *options, trace=True):
        env = {} if self.args.native_egl else self.mesa()
        if trace:
            env["WAYLAND_DEBUG"] = "client"
        return self.start(
            "nested", self.args.compositor, "--backend", "nested", "--fullscreen",
            "--scale", "1", "--no-splash", "--no-xwayland", "--config", self.config,
            *options, WAYLAND_DISPLAY="host", **env,
        )

    def log(self, name):
        return (self.path / f"{name}.log").read_text(errors="replace")

    @contextlib.contextmanager
    def ipc(self):
        path = wait_for("socket IPC absent", lambda: next(self.runtime.glob("coquille-wayland-*.sock"), None))
        with socket.socket(socket.AF_UNIX) as connection:
            connection.settimeout(1)
            connection.connect(str(path))
            with connection.makefile("rb") as stream:
                yield connection, stream

    @staticmethod
    def event(stream, name):
        while line := stream.readline():
            result = json.loads(line)
            if result["event"] == name:
                return result
        raise RuntimeError(f"IPC fermé avant {name}")

    def check_ipc(self):
        try:
            with self.ipc() as (connection, stream):
                self.event(stream, "state")
                connection.sendall(b'{"command":"reload_config"}\n')
                self.event(stream, "config_changed")
        except TimeoutError as error:
            raise RuntimeError("délai IPC dépassé pendant la relecture de configuration") from error

    def set_client_hidden(self, hidden):
        with self.ipc() as (connection, stream):
            window, = self.event(stream, "state")["windows"]
            command = {"command": "minimize" if hidden else "activate", "window": window["id"]}
            connection.sendall((json.dumps(command) + "\n").encode())
            while self.event(stream, "state")["windows"][0]["minimized"] != hidden:
                pass

    def set_hidden(self, hidden, index):
        value = json.dumps(hidden)
        script = self.path / f"visibility-{index}.js"
        script.write_text(
            'const window = workspace.windowList().find(w => w.caption === "coquille");\n'
            f'window.minimized = {value};\n'
            f'console.log("nested-{index}: " + window.minimized);\n'
        )
        script_id = self.bus("call", *SCRIPTING, "loadScript", "s", str(script)).stdout.split()[1]
        self.bus("call", "org.kde.KWin", f"/Scripting/Script{script_id}", "org.kde.kwin.Script", "run")
        wait_for(f"KWin n'a pas confirmé la visibilité {value}",
                 lambda: f"nested-{index}: {value}" in self.log("kwin"))

    def commits(self):
        protocol = self.log("nested")
        # Count attachments to the top-level, excluding decoration subsurfaces.
        surface = re.search(r"\.get_xdg_surface\([^,]+, (wl_surface[@#]\d+)\)", protocol)
        return len(re.findall(rf"{surface[1]}\.attach\(wl_buffer[@#]", protocol)) if surface else 0

    def idle(self, nested, dock):
        def cpu_ticks():
            fields = Path(f"/proc/{nested.pid}/stat").read_text().rsplit(")", 1)[1].split()
            return int(fields[11]) + int(fields[12])

        time.sleep(1)
        start = time.monotonic()
        ticks = cpu_ticks()
        commits = self.commits()
        time.sleep(3)
        elapsed = time.monotonic() - start
        cpu = (cpu_ticks() - ticks) * 100 / (elapsed * os.sysconf("SC_CLK_TCK"))
        attached = self.commits() - commits
        print(f"  repos : {cpu:.2f} % d'un cœur, {attached} nouvelles images hôte",
              flush=True)
        # The dock may update its clock or a status indicator at rest.
        assert attached <= (3 if dock else 0), "la fenêtre immobile soumet des images en continu"

    def cadence(self, dock):
        self.start_host()
        options = ["--exit-after", "16"]
        if dock:
            options += ["--spawn", f"exec env -u WAYLAND_DEBUG {shlex.quote(str(self.args.dock))} --backends compositor"]
        nested = self.start_nested(*options)
        wait_for("première image hôte absente", self.commits)
        if dock:
            wait_for("dock absent", lambda: "coquille-dock created" in self.log("nested"))
        self.idle(nested, dock)
        display = next(self.runtime.glob("coquille-wayland-*.sock")).stem.removeprefix("coquille-")
        self.start("gears", "es2gears_wayland", WAYLAND_DISPLAY=display, WAYLAND_DEBUG="client", **self.mesa())

        def callbacks():
            return len(re.findall(r"wl_callback[@#]\d+\.done\([1-9]\d*\)", self.log("gears")))

        wait_for("client EGL sans cadence visible", lambda: callbacks() >= 15)
        for cycle in range(2):
            self.set_hidden(True, cycle * 2)
            # KWin may still draw the minimisation animation.
            time.sleep(0.65)
            hidden = self.commits(), callbacks()
            self.check_ipc()
            time.sleep(1)
            self.check_ipc()
            assert (self.commits(), callbacks()) == hidden, (
                "le rendu continue alors que l'hôte est masqué", hidden, self.commits(), callbacks())
            self.set_hidden(False, cycle * 2 + 1)
            wait_for("le rendu ne reprend pas", lambda: self.commits() >= hidden[0] + 10)
            wait_for("le client ne reprend pas", lambda: callbacks() >= hidden[1] + 10)
            self.check_ipc()
            print(f"  cycle {cycle + 1} : masqué {hidden}, reprise {(self.commits(), callbacks())}")
        self.set_client_hidden(True)
        time.sleep(0.25)
        paused = callbacks()
        time.sleep(0.5)
        assert callbacks() == paused, "le client masqué reçoit encore des rappels"
        self.set_client_hidden(False)
        wait_for("le client réaffiché ne reprend pas", lambda: callbacks() >= paused + 10)
        self.set_hidden(True, 4)
        time.sleep(0.65)
        with self.ipc() as (connection, stream):
            self.event(stream, "state")
            connection.sendall(b'{"command":"quit"}\n')
        assert nested.wait(timeout=3) == 0, "sortie normale en échec"

    def file_chooser(self):
        self.start_host()
        nested = self.start_nested("--exit-after", "12")
        wait_for("première image hôte absente", self.commits)
        path = next(self.runtime.glob("coquille-wayland-*.sock"))
        display = path.stem.removeprefix("coquille-")
        files = self.start("files", self.args.files, "--portal", "--session", **self.mesa(),
                           COQUILLE_SOCKET=str(path), WAYLAND_DISPLAY=display)
        wait_for("portail Fichiers absent", lambda: self.bus("status", PORTAL, check=False).returncode == 0)
        commits = self.commits()
        request = self.start(
            "request", "busctl", "--address=" + self.env["DBUS_SESSION_BUS_ADDRESS"], "--timeout=12",
            "call", PORTAL, "/org/freedesktop/portal/desktop", "org.freedesktop.impl.portal.FileChooser",
            "OpenFile", "osssa{sv}", "/org/freedesktop/portal/desktop/request/test/picker",
            "test.egl", "", "Régression EGL", "0",
        )
        with self.ipc() as (connection, stream):
            while not any("Régression EGL" in w["title"] for w in self.event(stream, "state")["windows"]):
                pass
            wait_for("dialogue sans image hôte", lambda: self.commits() > commits)
            assert request.poll() is None, "le dialogue est déjà fermé"
            connection.sendall(b'{"command":"quit"}\n')
        assert nested.wait(timeout=3) == 0, "sortie avec dialogue en échec"
        assert files.wait(timeout=4) == 0, "le portail Fichiers n'a pas suivi la session"
        assert request.wait(timeout=2) == 0 and self.log("request").startswith("ua{sv} 1 "), (
            "le dialogue n'a pas été annulé")

    def watchdog(self):
        # Predictably block the initial Wayland handshake, before the event
        # loop could run. The independent subprocess timeout stays armed.
        with socket.socket(socket.AF_UNIX) as host:
            host.bind(str(self.runtime / "host"))
            host.listen()
            nested = self.start_nested("--exit-after", "1", trace=False)
            assert nested.wait(timeout=8) == 3, "la sortie de secours est en échec"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compositor", type=Path, default=Path("target/release/coquille"))
    parser.add_argument("--dock", type=Path, default=Path("target/release/coquille-dock"))
    parser.add_argument("--files", type=Path, default=Path("target/release/coquille-files"))
    parser.add_argument("--native-egl", action="store_true", help="utiliser le pilote EGL par défaut pour Coquille")
    cases = ("bare", "dock", "file-chooser", "watchdog")
    parser.add_argument("cases", nargs="*", choices=cases)
    args = parser.parse_args()
    signal.signal(signal.SIGALRM, trial_timeout)
    signal.signal(signal.SIGTERM, terminate)
    for key in ("compositor", "dock", "files"):
        setattr(args, key, getattr(args, key).resolve())
    logs = Path(tempfile.mkdtemp(prefix="coquille-egl-", dir="/tmp"))
    print(f"Journaux dans {logs}", flush=True)
    failures = []
    for case in args.cases or cases:
        print(case, flush=True)
        path = logs / case
        path.mkdir()
        try:
            with contextlib.ExitStack() as cleanup:
                signal.alarm(22)
                try:
                    trial = Trial(path, args, cleanup)
                    if case in ("bare", "dock"):
                        trial.cadence(dock=case == "dock")
                    elif case == "file-chooser":
                        trial.file_chooser()
                    elif case == "watchdog":
                        trial.watchdog()
                finally:
                    signal.alarm(0)
        except (RuntimeError, ValueError, OSError, AssertionError, subprocess.SubprocessError) as error:
            print(f"  Échec : {error}", flush=True)
            failures.append(case)
    return bool(failures)


if __name__ == "__main__":
    raise SystemExit(main())
