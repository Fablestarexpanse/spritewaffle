"""ComfyUI HTTP/WebSocket client: connect, validate, upload, queue, wait, download. Stdlib HTTP."""
from __future__ import annotations

import json
import time
import urllib.error
import urllib.parse
import urllib.request
import os
import uuid
from pathlib import Path

from . import templates


DEFAULT_URL = os.environ.get("SPRITEWAFFLE_COMFY", "http://127.0.0.1:8188")


class ComfyError(RuntimeError):
    pass


HISTORY_CHECK = 30.0                             # seconds between /history checks while waiting on the websocket
QUEUE_POLL = 5.0                                 # seconds between checks while a prompt waits in ComfyUI's queue

class ComfyClient:
    def __init__(self, base: str = DEFAULT_URL, timeout: float = 30):
        self.base = base.rstrip("/")
        self.timeout = timeout
        self.client_id = uuid.uuid4().hex
        self._object_info: dict | None = None

    # --- plumbing -----------------------------------------------------------------------
    def _req(self, path: str, data: bytes | None = None, headers: dict | None = None) -> bytes:
        req = urllib.request.Request(self.base + path, data=data, headers=headers or {})
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as r:
                return r.read()
        except urllib.error.HTTPError as e:
            raise ComfyError(f"{path}: HTTP {e.code} {e.read()[:500]!r}") from e
        except urllib.error.URLError as e:
            raise ComfyError(f"cannot reach ComfyUI at {self.base}: {e.reason}") from e

    def _json(self, path: str, payload: dict | None = None) -> dict:
        data = json.dumps(payload).encode() if payload is not None else None
        hdr = {"Content-Type": "application/json"} if payload is not None else {}
        return json.loads(self._req(path, data, hdr))

    # --- API ----------------------------------------------------------------------------
    def system_stats(self) -> dict:
        return self._json("/system_stats")

    def object_info(self) -> dict:
        if self._object_info is None:
            self._object_info = self._json("/object_info")
        return self._object_info

    def check(self) -> dict:
        stats = self.system_stats()
        info = self.object_info()
        return {"version": stats.get("system", {}).get("comfyui_version"), "node_count": len(info),
                "devices": [d.get("name") for d in stats.get("devices", [])]}

    def missing_nodes(self, workflow: dict) -> list[str]:
        info = self.object_info()
        return sorted(c for c in templates.class_types(workflow) if c not in info)

    def free(self) -> None:
        """Unload models and free VRAM (ComfyUI /free). Used before a heavy model family change:
        measured 2026-11-21, TRELLIS.2 ran out of memory (22.7 GB held) right after H3 Image."""
        try:
            self._json("/free", {"unload_models": True, "free_memory": True})
        except (ComfyError, ValueError):                 # empty reply body is fine
            pass

    def upload_image(self, path: str | Path, overwrite: bool = True) -> str:
        """POST /upload/image (multipart). Returns the name to put in LoadImage inputs."""
        path = Path(path)
        boundary = uuid.uuid4().hex
        parts = [
            f"--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"sw_{uuid.uuid4().hex[:8]}_{path.name}\"\r\n"
            f"Content-Type: image/png\r\n\r\n".encode() + path.read_bytes() + b"\r\n",
            f"--{boundary}\r\nContent-Disposition: form-data; name=\"overwrite\"\r\n\r\n"
            f"{'true' if overwrite else 'false'}\r\n".encode(),
            f"--{boundary}--\r\n".encode(),
        ]
        r = json.loads(self._req("/upload/image", b"".join(parts),
                                 {"Content-Type": f"multipart/form-data; boundary={boundary}"}))
        return f"{r['subfolder']}/{r['name']}" if r.get("subfolder") else r["name"]

    def queue(self, workflow: dict) -> str:
        missing = self.missing_nodes(workflow)
        if missing:
            raise ComfyError(f"ComfyUI lacks nodes: {missing}")
        r = self._json("/prompt", {"prompt": workflow, "client_id": self.client_id})
        if r.get("node_errors"):
            raise ComfyError(f"node errors: {r['node_errors']}")
        return r["prompt_id"]

    def history(self, prompt_id: str) -> dict | None:
        return self._json(f"/history/{prompt_id}").get(prompt_id)

    def _wait_started(self, prompt_id: str, queued_limit: float = 12 * 3600, poll: float | None = None) -> None:
        """Return once the prompt is no longer pending in ComfyUI's queue (running or finished)."""
        end = time.time() + queued_limit
        while time.time() < end:
            try:
                pending = self._json("/queue").get("queue_pending", [])
            except Exception:                    # noqa: BLE001 - no /queue (mock, proxy): don't wait
                return
            if not any(len(p) > 1 and p[1] == prompt_id for p in pending):
                return
            time.sleep(QUEUE_POLL if poll is None else poll)
        raise ComfyError(f"prompt {prompt_id} still queued after {queued_limit / 3600:g} h")

    def wait(self, prompt_id: str, timeout: float = 3600, poll: float = 1.0, on_progress=None) -> dict:
        """Block until the prompt finishes. Listens on /ws for progress when available,
        always confirms completion via /history. The timeout counts from when ComfyUI starts the prompt:
        time spent waiting behind other work in ComfyUI's queue (a long video, the user's own runs) does
        not count, up to `queued_limit` seconds."""
        self._wait_started(prompt_id)
        deadline = time.time() + timeout
        try:
            self._ws_wait(prompt_id, deadline, on_progress)
        except Exception:
            pass                                 # no websocket (mock, proxy): fall back to polling
        while time.time() < deadline:
            h = self.history(prompt_id)
            if h:
                status = h.get("status", {})
                if status.get("status_str") == "error":
                    raise ComfyError(f"prompt {prompt_id} failed: {status.get('messages')}")
                if status.get("completed", True):
                    return h
            time.sleep(poll)
        raise ComfyError(f"prompt {prompt_id} timed out")

    def _ws_wait(self, prompt_id: str, deadline: float, on_progress) -> None:
        from websockets.sync.client import connect
        url = self.base.replace("http", "ws", 1) + f"/ws?clientId={self.client_id}"
        with connect(url, open_timeout=3) as ws:
            while time.time() < deadline:
                try:
                    msg = ws.recv(timeout=max(1.0, min(HISTORY_CHECK, deadline - time.time())))
                except TimeoutError:
                    # ComfyUI only sends progress to the client that queued the prompt; another waiter (or a
                    # missed message) would hear nothing, so look at /history now and then
                    if self.history(prompt_id):
                        return
                    continue
                if isinstance(msg, bytes):
                    continue                     # preview images
                m = json.loads(msg)
                d = m.get("data", {})
                if d.get("prompt_id") not in (None, prompt_id):
                    continue
                if m["type"] == "progress" and on_progress:
                    on_progress(d.get("value"), d.get("max"))
                if m["type"] == "executing" and d.get("node") is None and d.get("prompt_id") == prompt_id:
                    return
                if m["type"] in ("execution_error", "execution_interrupted"):
                    return

    def download_outputs(self, hist: dict, node: str | None, out_dir: str | Path) -> list[Path]:
        """GET /view for every file the node (or all nodes) produced."""
        out = Path(out_dir)
        out.mkdir(parents=True, exist_ok=True)
        outputs = hist.get("outputs", {})
        nodes = [str(node)] if node is not None else list(outputs)
        files = []
        for nid in nodes:
            for key, items in outputs.get(nid, {}).items():
                if not isinstance(items, list):
                    continue
                for it in items:
                    if not isinstance(it, dict) or "filename" not in it:
                        continue
                    q = urllib.parse.urlencode({"filename": it["filename"], "subfolder": it.get("subfolder", ""),
                                                "type": it.get("type", "output")})
                    p = out / it["filename"]
                    p.write_bytes(self._req(f"/view?{q}"))
                    files.append(p)
        if not files:
            raise ComfyError(f"no output files on node {node}")
        return files

    def run_text(self, slot: str, values: dict, base: Path | None = None, timeout: float = 600) -> dict:
        """Like run_template, for templates whose output node returns text (e.g. PreviewAny after
        a text-generation node). Returns provenance with "text"."""
        wf, mp = templates.load(slot, base)
        vals = dict(values)
        if vals.get("ref_images"):
            vals["ref_images"] = [self.upload_image(p) for p in vals["ref_images"]]
        prompt_id = self.queue(templates.inject(wf, mp, vals))
        out = self.wait(prompt_id, timeout=timeout).get("outputs", {}).get(str(mp["output_node"]), {})
        text = out.get("text")
        if isinstance(text, list):
            text = "".join(str(t) for t in text)
        if not text:
            raise ComfyError(f"{slot}: no text output on node {mp['output_node']}: {list(out)}")
        return {"slot": slot, "prompt_id": prompt_id, "text": text.strip()}

    def run_template(self, slot: str, values: dict, out_dir: str | Path,
                     base: Path | None = None, timeout: float = 3600) -> dict:
        """Upload image params, inject, queue, wait, download. Returns provenance."""
        wf, mp = templates.load(slot, base)
        vals = dict(values)
        for k in templates.IMAGE_PARAMS:
            if vals.get(k) is None:
                continue
            if k == "ref_images":
                vals[k] = [self.upload_image(p) for p in vals[k]]
            else:
                vals[k] = self.upload_image(vals[k])
        prompt_id = self.queue(templates.inject(wf, mp, vals))
        hist = self.wait(prompt_id, timeout=timeout)
        files = self.download_outputs(hist, mp["output_node"], out_dir)
        return {"slot": slot, "prompt_id": prompt_id, "values": {k: v for k, v in values.items()},
                "files": [str(f) for f in files]}
